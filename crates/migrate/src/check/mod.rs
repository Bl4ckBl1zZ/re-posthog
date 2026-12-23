//! `migrate check`: looks at the source and says what would be lost, change or
//! stop the migration. Follows 2.5 of `docs/compat/migration`.
//!
//! How it stays light on a live server, for each kind of question:
//! - Schema, sizes: catalogs only.
//! - Counts in Postgres: one statement in a read-only transaction, at most
//!   `MIGRATE_COUNT_SECONDS` each, one at a time. If a table is too long to count,
//!   the estimate of the statistics is shown as such, never for access rules.
//! - Lists of rows: with `LIMIT`, or page by page.
//! - Memory of Postgres: 32 MB per sort or hash (`work_mem`), and no parallel workers.
//!   What needs more goes to temporary files on the disk of the source. So keys of
//!   persons and distinct ids are counted in ranges of an index, which stay below it.
//!   What is left are open rows of `posthog_asyncdeletion`: from about 200,000 on they are
//!   sorted on the disk, in 20 MB per 200,000 rows. The same holds for the ranges if a fork has
//!   dropped the index: then each of them reads the whole table, and still sorts in memory.
//! - ClickHouse: one query at a time with the limits of [`crate::source`], over a few
//!   partitions with up to [`events::ROWS_PER_QUERY`] rows, and only the columns
//!   it needs. JSON is read only for a sample.
//! - Object stores: one listing per prefix with limits for number and time, of which only
//!   sums and what something refers to stay in memory, and a few blocks per month and store.
//!
//! A question without an answer is a blocker of its own, never a pass. That holds for
//! tables that are locked or that the login may not see, and for lists that were cut.

use std::time::Instant;

pub(crate) mod accounts;
mod acting;
mod assigned;
mod deletes;
pub mod events;
mod formats;
mod instance;
mod ordinary;
mod persons;
mod product;
pub(crate) mod products;
pub mod recordings;
mod secrets;

pub use product::{HUGE_COHORT, HUGE_FLAG, named_with_flags};

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::cli::Say;
use crate::config::Config;
use crate::progress::{Fingerprint, Progress, ProgressError, Severity, Unit, UnitId};
use crate::report::{Found, Report, Section};
use crate::schema::{ChTable, SourceSchema, Table};
use crate::secret::Redactor;
use crate::source::clickhouse::ChQuery;
use crate::source::postgres::PgQuery;
use crate::source::{Source, SourceError, ident};

/// Step name in `migration_findings`.
pub const STEP: &str = "check";
/// Entities in `migration_units`: one unit per check, and one per part of a check.
pub const CHECKS: &str = "check";
/// The unit of [`CHECKS`] that stands for the whole run.
pub const RUN: &str = "run";
const PARTS: &str = "check_part";
/// An interrupted run goes on only for so long. After that the source has changed.
const RESUME_HOURS: i64 = 24;

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Progress(#[from] ProgressError),
}

/// Everything a check needs.
pub struct Ctx<'a> {
    pub config: &'a Config,
    pub source: &'a Source,
    pub schema: SourceSchema,
    progress: &'a dyn Progress,
    redactor: Redactor,
    say: &'a Say,
}

type Run = for<'a> fn(&'a Ctx<'a>, &'a mut Section) -> BoxFuture<'a, Result<(), CheckError>>;

/// One line of the list below.
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    run: Run,
}

macro_rules! check {
    ($id:literal, $title:literal, $run:path) => {
        Check {
            id: $id,
            title: $title,
            run: |ctx, section| Box::pin($run(ctx, section)),
        }
    };
}

/// All checks, in the order in which they run.
pub const ALL: &[Check] = &[
    check!(
        "connections",
        "Connections and versions",
        instance::connections
    ),
    check!("schema", "Tables and columns", instance::shape),
    check!(
        "projects",
        "Organisations, projects and environments",
        accounts::tenancy
    ),
    check!("access", "Who may see what", accounts::access),
    check!(
        "sign-in",
        "Users, passwords and API keys",
        accounts::sign_in
    ),
    check!("secrets", "Encrypted values", secrets::secrets),
    check!(
        "persons",
        "Persons, groups and static cohorts",
        persons::persons
    ),
    check!("events", "Events", events::events),
    check!("deletes", "Deletes that are not done", deletes::deletes),
    check!("recordings", "Recordings", recordings::recordings),
    check!("insights", "Insights and dashboards", product::insights),
    check!("flags", "Feature flags", product::flags),
    check!("cohorts", "Cohorts and actions", product::cohorts),
    check!(
        "transformations",
        "Changes to events at intake",
        products::transformations
    ),
    check!(
        "products",
        "Products that would stay behind",
        products::left_behind
    ),
    check!(
        "others",
        "Other things that are not copied",
        products::others
    ),
    check!("acting", "What sends messages by itself", acting::acting),
    check!("volumes", "Sizes and times", products::volumes),
];

/// Checks that look for tables in ClickHouse, where a table that is not there means
/// "nothing in use".
const CLICKHOUSE: [&str; 7] = [
    "schema",
    "persons",
    "events",
    "deletes",
    "recordings",
    "products",
    "volumes",
];

/// Runs all checks, or the rest of an interrupted run.
pub async fn run(
    config: &Config,
    source: &Source,
    progress: &dyn Progress,
    fresh: bool,
    say: &Say,
) -> Result<Report, CheckError> {
    let this_run = UnitId::new(CHECKS, RUN);
    // Another version or configuration could answer differently.
    let settings = config.fingerprint();
    let old = progress.unit(&this_run).await?;
    let old = old.filter(|unit| unit.completed_at.is_none() && !fresh);
    let started = old.and_then(|unit| {
        let cursor = unit.cursor?;
        let started: DateTime<Utc> = cursor["started_at"].as_str()?.parse().ok()?;
        let recent = (Utc::now() - started).num_hours() < RESUME_HOURS;
        (recent && cursor["settings"] == settings.as_str()).then_some(started)
    });
    let started = if let Some(started) = started {
        say(&format!(
            "going on with the run of {} that was interrupted; what it has answered is from then",
            started.format("%Y-%m-%d %H:%M UTC")
        ));
        started
    } else {
        progress.forget(&[CHECKS, PARTS]).await?;
        let started = Utc::now();
        let unit = Unit {
            cursor: Some(json!({"started_at": started, "settings": settings})),
            ..Unit::default()
        };
        progress.save(&this_run, &unit, STEP, &[]).await?;
        started
    };

    let ctx = Ctx::new(config, source, progress, say).await?;
    let mut sections = Vec::new();
    for (n, check) in ALL.iter().enumerate() {
        let id = UnitId::new(CHECKS, check.id);
        let saved = progress.unit(&id).await?;
        let saved = saved
            .filter(|unit| unit.completed_at.is_some())
            .and_then(|unit| serde_json::from_value::<Section>(unit.cursor?).ok());
        if let Some(section) = saved {
            sections.push(section);
            continue;
        }
        say(&format!("[{}/{}] {}", n + 1, ALL.len(), check.title));
        let mut section = Section::new(check.id, check.title);
        let start = Instant::now();
        match (check.run)(&ctx, &mut section).await {
            Err(CheckError::Source(error)) if !error.is_fatal() => {
                section.unanswered(check.title, &error);
            }
            result => result?,
        }
        if CLICKHOUSE.contains(&check.id) && !ctx.schema.clickhouse.rights.database {
            let missing = "this login may not see every table of the database, and hidden tables \
                           look as if they were not there. See the rights in `migrate --help`";
            section.unanswered("tables in ClickHouse", &missing);
        }
        section.seconds = start.elapsed().as_secs_f64();
        section.clean(&ctx.redactor);
        let unit = Unit {
            cursor: serde_json::to_value(&section).ok(),
            completed_at: section.unanswered.is_empty().then(Utc::now),
            ..Unit::default()
        };
        progress.save(&id, &unit, STEP, &section.findings).await?;
        sections.push(section);
    }
    // Done, also with open questions: the next run asks everything again. Only a run
    // that was cut off is gone on with.
    let unit = Unit {
        cursor: Some(json!({"started_at": started, "settings": settings})),
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    progress.save(&this_run, &unit, STEP, &[]).await?;
    progress.finish(STEP).await?;
    let mut findings = progress.findings().await?;
    findings.retain(|finding| finding.step == STEP);
    let mut report = Report::new(STEP, &config.source_name, started, sections, findings);
    report.paused_seconds = source.gate.paused().as_secs();
    Ok(report)
}

/// A count, or the estimate of the statistics if counting takes too long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count {
    pub rows: i64,
    pub estimated: bool,
}

impl From<Count> for Value {
    fn from(count: Count) -> Self {
        if count.estimated {
            json!(format!("about {}", count.rows))
        } else {
            json!(count.rows)
        }
    }
}

impl<'a> Ctx<'a> {
    pub async fn new(
        config: &'a Config,
        source: &'a Source,
        progress: &'a dyn Progress,
        say: &'a Say,
    ) -> Result<Self, SourceError> {
        let person_table = config.posthog_setting("PERSON_TABLE_NAME");
        Ok(Self {
            config,
            source,
            schema: SourceSchema::read(source, person_table).await?,
            progress,
            redactor: config.redactor(),
            say,
        })
    }

    pub fn has_table(&self, table: &str) -> bool {
        self.schema.postgres(table).is_some()
    }

    /// A query on the database that has this table.
    pub fn pg(&self, table: &str, sql: impl Into<String>) -> PgQuery<'a> {
        self.schema
            .connection(self.source, table)
            .query(sql)
            .time(self.config.limits.count_time)
    }

    pub fn ch(&self, sql: impl Into<String>) -> ChQuery<'a> {
        self.source.clickhouse.query(sql)
    }

    /// Rows of a table that match a condition, 0 if there is no such table. For all
    /// rows of a large table it can be an estimate, so use [`Ctx::found`] for
    /// everything that stops the migration.
    /// `condition` must be constant text of this program.
    pub async fn count(&self, table: &str, condition: &str) -> Result<Count, SourceError> {
        let Some(shape) = self.schema.postgres(table) else {
            return Ok(Count {
                rows: 0,
                estimated: false,
            });
        };
        let sql = format!("SELECT count(*) FROM {} WHERE {condition}", ident(table));
        match self.pg(table, sql).scalar::<i64>().await {
            // Without statistics the estimate is -1, or 0 for a table that is not empty.
            Err(error) if error.is_limit() && condition == "true" && shape.rows_estimate > 0 => {
                Ok(Count {
                    rows: shape.rows_estimate,
                    estimated: true,
                })
            }
            result => Ok(Count {
                rows: result?,
                estimated: false,
            }),
        }
    }

    /// Counts exactly, and notes which rows they are: by primary key.
    pub async fn found(&self, table: &str, condition: &str) -> Result<Found, SourceError> {
        let id = self.schema.postgres(table).map(row_id).unwrap_or_default();
        self.found_by(table, &id, condition).await
    }

    /// The same for access rules: a changed rule is another one, with the same key too.
    pub async fn found_rules(&self, table: &str, condition: &str) -> Result<Found, SourceError> {
        self.found_by(table, "t::text", condition).await
    }

    async fn found_by(&self, table: &str, id: &str, condition: &str) -> Result<Found, SourceError> {
        if !self.has_table(table) {
            return Ok(0.into());
        }
        let hash = if self.schema.connection(self.source, table).version() >= 110_000 {
            format!("hashtextextended({id}, 0)")
        } else {
            format!("hashtext({id})")
        };
        let sql = format!(
            "SELECT count(*), coalesce(sum({hash}::numeric), 0)::text FROM {} t WHERE {condition}",
            ident(table)
        );
        let (count, sum): (i64, String) = self.pg(table, sql).one().await?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let sum = sum.parse::<i128>().unwrap_or_default() as u64;
        Ok(Found {
            count,
            ids: Some(Fingerprint(sum)),
        })
    }

    /// Rows of a ClickHouse table by its catalog.
    pub fn rows(&self, section: &mut Section, table: &ChTable) -> i64 {
        let Some(rows) = table.rows else {
            section.unanswered(&table.name, &"ClickHouse does not tell its number of rows");
            return 0;
        };
        i64::try_from(rows).unwrap_or(i64::MAX)
    }

    /// Runs a part of a long check and saves its answer, so that an interrupted run
    /// does not ask again.
    pub async fn part<T: Serialize + DeserializeOwned>(
        &self,
        name: &str,
        work: impl Future<Output = Result<T, SourceError>>,
    ) -> Result<T, CheckError> {
        let id = UnitId::new(PARTS, name);
        let saved = self.progress.unit(&id).await?;
        let saved = saved.and_then(|unit| serde_json::from_value(unit.cursor?).ok());
        if let Some(saved) = saved {
            return Ok(saved);
        }
        let answer = work.await?;
        let mut cursor = serde_json::to_value(&answer).unwrap_or_default();
        self.redactor.clean_json(&mut cursor);
        let unit = Unit {
            cursor: Some(cursor),
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        self.progress.save(&id, &unit, STEP, &[]).await?;
        Ok(answer)
    }

    pub fn say(&self, text: &str) {
        (self.say)(text);
    }
}

/// A question of the simplest kind: rows of a Postgres table that match a condition.
pub struct Look {
    pub table: &'static str,
    /// Without this column there is nothing to ask. Empty: the table is enough.
    pub column: &'static str,
    pub condition: &'static str,
    pub severity: Severity,
    pub entity: &'static str,
    pub reason: &'static str,
}

/// Asks all questions of a list.
pub async fn look(ctx: &Ctx<'_>, section: &mut Section, list: &[Look]) -> Result<(), CheckError> {
    for one in list {
        let there = if one.column.is_empty() {
            ctx.has_table(one.table)
        } else {
            ctx.schema.has(one.table, one.column)
        };
        if !there {
            continue;
        }
        // A changed rule for access is another one, also with the same key.
        let found = if one.entity == "access" && !one.table.starts_with("posthog_") {
            ctx.found_rules(one.table, one.condition).await
        } else {
            ctx.found(one.table, one.condition).await
        };
        if let Some(found) = answer(section, one.table, found)? {
            section.find(one.severity, one.entity, one.table, one.reason, found);
        }
    }
    Ok(())
}

/// SQL that gives the primary key of a row as text.
fn row_id(table: &Table) -> String {
    if table.primary_key.is_empty() {
        // Views and foreign tables have no `ctid`; every row of a table can be told by it.
        let has_ctid = matches!(table.relkind.as_str(), "r" | "p" | "m");
        return if has_ctid { "ctid::text" } else { "t::text" }.into();
    }
    let parts = table
        .primary_key
        .iter()
        .map(|name| format!("{}::text", ident(name)));
    format!("concat_ws('/', {})", parts.collect::<Vec<_>>().join(", "))
}

/// Notes a question that failed and goes on, unless the error ends the run.
pub fn answer<T, E: Into<CheckError>>(
    section: &mut Section,
    question: &str,
    result: Result<T, E>,
) -> Result<Option<T>, CheckError> {
    match result.map_err(Into::into) {
        Ok(value) => Ok(Some(value)),
        Err(CheckError::Source(error)) if !error.is_fatal() => {
            section.unanswered(question, &error);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
