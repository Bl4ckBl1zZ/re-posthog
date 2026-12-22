//! `migrate check`: looks at the source and says what would be lost, change or
//! stop the migration. Follows 2.5 of `docs/compat/migration`.
//!
//! How it stays light on a live server, for each kind of question:
//! - Schema, sizes: catalogs only.
//! - Counts in Postgres: one statement in a read-only transaction, at most
//!   [`COUNT_TIME`] each, one at a time. If that is too long, the estimate of the
//!   statistics is shown as such.
//! - Lists of rows: with `LIMIT`, or page by page.
//! - ClickHouse: one query at a time with the limits of [`crate::source`], over a few
//!   partitions with up to [`events::ROWS_PER_QUERY`] rows, and only the columns
//!   it needs. JSON is read only for a sample.
//! - Object stores: one listing per prefix with limits for number and time, and a few
//!   blocks per month and store.
//!
//! A question without an answer is a blocker of its own, never a pass.

use std::time::{Duration, Instant};

mod accounts;
mod deletes;
pub mod events;
mod instance;
mod persons;
mod product;
mod products;
pub mod recordings;
mod secrets;

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::cli::Say;
use crate::config::Config;
use crate::progress::{Progress, ProgressError, Unit, UnitId};
use crate::report::{Report, Section};
use crate::schema::SourceSchema;
use crate::secret::Redactor;
use crate::source::clickhouse::ChQuery;
use crate::source::postgres::PgQuery;
use crate::source::{Source, SourceError, ident};

/// Longest time for one count in Postgres.
pub const COUNT_TIME: Duration = Duration::from_secs(20);

/// Step name in `migration_findings`.
pub const STEP: &str = "check";
/// Entities in `migration_units`: one unit per check, and one per part of a check.
const CHECKS: &str = "check";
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
    check!("volumes", "Sizes and times", products::volumes),
];

/// Runs all checks, or the rest of an interrupted run.
pub async fn run(
    config: &Config,
    source: &Source,
    progress: &dyn Progress,
    fresh: bool,
    say: &Say,
) -> Result<Report, CheckError> {
    let this_run = UnitId::new(CHECKS, "run");
    // Another version or configuration could answer differently.
    let keys = &config.keys;
    let counts = (
        keys.secret_keys.len(),
        keys.encryption_salt_keys.len(),
        keys.salt_keys.len(),
        keys.flags_secret_keys.len(),
    );
    let settings = format!("{}{config:?}{counts:?}", env!("CARGO_PKG_VERSION"));
    let settings = Sha256::digest(settings.as_bytes());
    let settings: String = settings.iter().map(|byte| format!("{byte:02x}")).collect();
    let old = progress.unit(&this_run).await?;
    let old = old.filter(|unit| unit.completed_at.is_none() && !fresh);
    let started = old.and_then(|unit| {
        let cursor = unit.cursor?;
        let started: DateTime<Utc> = cursor["started_at"].as_str()?.parse().ok()?;
        let recent = (Utc::now() - started).num_hours() < RESUME_HOURS;
        (recent && cursor["settings"] == settings.as_str()).then_some(started)
    });
    let started = if let Some(started) = started {
        say("going on with the run that was interrupted");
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

    let person_table = config.posthog_setting("PERSON_TABLE_NAME");
    let ctx = Ctx {
        config,
        source,
        schema: SourceSchema::read(source, person_table).await?,
        progress,
        redactor: config.redactor(),
        say,
    };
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
    let found: Vec<_> = sections.iter().flat_map(|s| s.findings.clone()).collect();
    progress.retain_findings(STEP, &found).await?;
    if sections.iter().all(|section| section.unanswered.is_empty()) {
        let unit = Unit {
            cursor: Some(json!({"started_at": started, "settings": settings})),
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        progress.save(&this_run, &unit, STEP, &[]).await?;
    }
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
    pub fn has_table(&self, table: &str) -> bool {
        self.schema.postgres(table).is_some()
    }

    /// A query on the database that has this table.
    pub fn pg(&self, table: &str, sql: impl Into<String>) -> PgQuery<'a> {
        self.schema
            .connection(self.source, table)
            .query(sql)
            .time(COUNT_TIME)
    }

    pub fn ch(&self, sql: impl Into<String>) -> ChQuery<'a> {
        self.source.clickhouse.query(sql)
    }

    /// Rows of a table that match a condition, 0 if there is no such table.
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
            Err(SourceError::TimedOut { .. }) if condition == "true" => Ok(Count {
                rows: shape.rows_estimate.max(0),
                estimated: true,
            }),
            result => Ok(Count {
                rows: result?,
                estimated: false,
            }),
        }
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
