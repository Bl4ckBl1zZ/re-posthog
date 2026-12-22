//! What was done and what was found, kept in the target's `migration_units` and
//! `migration_findings`. A run that was interrupted goes on from there.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Row as _, Transaction};

use crate::config::Config;

/// Names a piece of work, such as entity `events`, unit `1/2026-03-01`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitId {
    pub entity: String,
    pub unit: String,
}

impl UnitId {
    pub fn new(entity: impl Into<String>, unit: impl Into<String>) -> Self {
        Self {
            entity: entity.into(),
            unit: unit.into(),
        }
    }
}

/// State of a unit. `read = written + skipped` has to hold when it is done.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Unit {
    /// Where to go on, or what the unit found out. Never holds secrets.
    pub cursor: Option<Value>,
    pub read: i64,
    pub written: i64,
    pub skipped: i64,
    pub checksum: Option<u64>,
    /// Set by the caller. The rows must be stored at the target before.
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    /// Stops the cutover until it is solved or an operator accepts it.
    Blocker,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Blocker => "blocker",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "info" => Self::Info,
            "warning" => Self::Warning,
            _ => Self::Blocker,
        }
    }
}

/// Something skipped, unsupported or different. `reason` must be the same text in
/// each run: numbers belong in `count`, and the thing it is about in `item`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    pub entity: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub item: String,
    pub reason: String,
    pub count: i64,
}

impl Finding {
    fn key(&self) -> (String, String, String) {
        (self.entity.clone(), self.item.clone(), self.reason.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoredFinding {
    pub id: i64,
    pub step: String,
    #[serde(flatten)]
    pub finding: Finding,
    pub accepted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProgressError {
    #[error("the target database failed: {0}")]
    Target(String),
    #[error("{0}")]
    WrongTarget(&'static str),
}

impl From<sqlx::Error> for ProgressError {
    fn from(error: sqlx::Error) -> Self {
        Self::Target(match error {
            sqlx::Error::Database(database) => {
                let code = database.code().unwrap_or_default();
                format!("error {code}")
            }
            sqlx::Error::Configuration(_) => "the address is not valid".into(),
            sqlx::Error::PoolTimedOut => "no connection".into(),
            sqlx::Error::Io(error) => error.kind().to_string(),
            _ => "unexpected answer".into(),
        })
    }
}

/// Where progress is kept. The source name is part of it, so two sources can be
/// migrated to one target.
#[async_trait]
pub trait Progress: Send + Sync {
    async fn unit(&self, id: &UnitId) -> Result<Option<Unit>, ProgressError>;

    /// All units of an entity by name.
    async fn units(&self, entity: &str) -> Result<BTreeMap<String, Unit>, ProgressError>;

    /// Stores the unit and its findings together. A finding that was there keeps its
    /// acceptance, unless it now concerns more than what was accepted.
    async fn save(
        &self,
        id: &UnitId,
        unit: &Unit,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError>;

    /// Removes the units of the entities, to start again.
    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError>;

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError>;

    /// Removes the findings of a step that are not in `keep`: they are solved.
    async fn retain_findings(&self, step: &str, keep: &[Finding]) -> Result<(), ProgressError>;

    /// Accepts findings. Returns how many there were.
    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError>;

    /// Whether a later run can go on from here.
    fn is_durable(&self) -> bool;
}

/// Progress in the target database.
pub struct TargetProgress {
    pool: PgPool,
    source: String,
}

impl TargetProgress {
    /// Refuses a database that is not ours, first of all the source.
    pub async fn connect(config: &Config) -> Result<Option<Self>, ProgressError> {
        let Some(target) = &config.target else {
            return Ok(None);
        };
        let sources = [Some(&config.postgres), config.persons.as_ref()];
        if sources
            .into_iter()
            .flatten()
            .any(|source| source.url.expose() == target.database_url.0)
        {
            return Err(ProgressError::WrongTarget("DATABASE_URL is the source"));
        }
        let options: sqlx::postgres::PgConnectOptions =
            target.database_url.0.parse().map_err(|_| {
                ProgressError::WrongTarget("the address of the target is not valid")
            })?;
        let options = sqlx::ConnectOptions::disable_statement_logging(options);
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(std::time::Duration::from_secs(10))
            .connect_with(options)
            .await?;
        // Compared by content too, since one database can have two addresses.
        let (posthog, ours): (bool, bool) = sqlx::query_as(
            "SELECT to_regclass('posthog_team') IS NOT NULL OR \
             to_regclass('django_migrations') IS NOT NULL OR \
             to_regclass('posthog_person') IS NOT NULL, \
             to_regclass('migration_units') IS NOT NULL AND \
             to_regclass('migration_findings') IS NOT NULL",
        )
        .fetch_one(&pool)
        .await?;
        if posthog {
            return Err(ProgressError::WrongTarget(
                "the target database holds tables of PostHog, so it looks like the source",
            ));
        }
        if !ours {
            return Err(ProgressError::WrongTarget(
                "the target database has no migration tables; start the new server once",
            ));
        }
        Ok(Some(Self::new(pool, &config.source_name)))
    }

    pub fn new(pool: PgPool, source: &str) -> Self {
        Self {
            pool,
            source: source.to_owned(),
        }
    }

    /// Saves in the caller's transaction, together with rows for the target.
    pub async fn save_in(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        id: &UnitId,
        unit: &Unit,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError> {
        sqlx::query(
            "INSERT INTO migration_units (source, entity, unit, cursor, rows_read, \
             rows_written, rows_skipped, checksum, completed_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::text::numeric, $9, now()) \
             ON CONFLICT (source, entity, unit) DO UPDATE SET cursor = excluded.cursor, \
             rows_read = excluded.rows_read, rows_written = excluded.rows_written, \
             rows_skipped = excluded.rows_skipped, checksum = excluded.checksum, \
             completed_at = excluded.completed_at, updated_at = now()",
        )
        .bind(&self.source)
        .bind(&id.entity)
        .bind(&id.unit)
        .bind(&unit.cursor)
        .bind(unit.read)
        .bind(unit.written)
        .bind(unit.skipped)
        .bind(unit.checksum.map(|sum| sum.to_string()))
        .bind(unit.completed_at)
        .execute(&mut **transaction)
        .await?;
        for finding in findings {
            // More than what was accepted, or worse: ask again.
            sqlx::query(
                "INSERT INTO migration_findings AS f \
                 (source, step, severity, entity, item, reason, count) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7) \
                 ON CONFLICT (source, step, entity, item, reason) DO UPDATE SET \
                 severity = excluded.severity, count = excluded.count, \
                 accepted_at = CASE WHEN excluded.count > f.count OR \
                 (excluded.severity = 'blocker' AND f.severity <> 'blocker') \
                 THEN NULL ELSE f.accepted_at END",
            )
            .bind(&self.source)
            .bind(step)
            .bind(finding.severity.as_str())
            .bind(&finding.entity)
            .bind(&finding.item)
            .bind(&finding.reason)
            .bind(finding.count)
            .execute(&mut **transaction)
            .await?;
        }
        Ok(())
    }
}

const UNIT_COLUMNS: &str = "unit, cursor, rows_read, rows_written, rows_skipped, \
     checksum::text AS checksum, completed_at";

fn read_unit(row: &sqlx::postgres::PgRow) -> Result<(String, Unit), sqlx::Error> {
    let checksum: Option<String> = row.try_get("checksum")?;
    let unit = Unit {
        cursor: row.try_get("cursor")?,
        read: row.try_get("rows_read")?,
        written: row.try_get("rows_written")?,
        skipped: row.try_get("rows_skipped")?,
        checksum: checksum.and_then(|sum| sum.parse().ok()),
        completed_at: row.try_get("completed_at")?,
    };
    Ok((row.try_get("unit")?, unit))
}

#[async_trait]
impl Progress for TargetProgress {
    async fn unit(&self, id: &UnitId) -> Result<Option<Unit>, ProgressError> {
        let sql = format!(
            "SELECT {UNIT_COLUMNS} FROM migration_units \
             WHERE source = $1 AND entity = $2 AND unit = $3"
        );
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&self.source)
            .bind(&id.entity)
            .bind(&id.unit)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|row| read_unit(&row)).transpose()?.map(|row| row.1))
    }

    async fn units(&self, entity: &str) -> Result<BTreeMap<String, Unit>, ProgressError> {
        let sql =
            format!("SELECT {UNIT_COLUMNS} FROM migration_units WHERE source = $1 AND entity = $2");
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(&self.source)
            .bind(entity)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(read_unit).collect::<Result<_, _>>()?)
    }

    async fn save(
        &self,
        id: &UnitId,
        unit: &Unit,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError> {
        let mut transaction = self.pool.begin().await?;
        self.save_in(&mut transaction, id, unit, step, findings)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError> {
        sqlx::query("DELETE FROM migration_units WHERE source = $1 AND entity = ANY($2)")
            .bind(&self.source)
            .bind(entities)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError> {
        let rows = sqlx::query(
            "SELECT id, step, severity, entity, item, reason, count, accepted_at \
             FROM migration_findings WHERE source = $1 ORDER BY id",
        )
        .bind(&self.source)
        .fetch_all(&self.pool)
        .await?;
        let rows = rows.iter().map(|row| {
            Ok(StoredFinding {
                id: row.try_get("id")?,
                step: row.try_get("step")?,
                finding: Finding {
                    severity: Severity::parse(row.try_get("severity")?),
                    entity: row.try_get("entity")?,
                    item: row.try_get("item")?,
                    reason: row.try_get("reason")?,
                    count: row.try_get("count")?,
                },
                accepted_at: row.try_get("accepted_at")?,
            })
        });
        Ok(rows.collect::<Result<_, sqlx::Error>>()?)
    }

    async fn retain_findings(&self, step: &str, keep: &[Finding]) -> Result<(), ProgressError> {
        let column = |get: fn(&Finding) -> &String| -> Vec<String> {
            keep.iter().map(|finding| get(finding).clone()).collect()
        };
        sqlx::query(
            "DELETE FROM migration_findings f WHERE source = $1 AND step = $2 AND NOT EXISTS \
             (SELECT 1 FROM unnest($3::text[], $4::text[], $5::text[]) AS k (entity, item, reason) \
              WHERE (k.entity, k.item, k.reason) = (f.entity, f.item, f.reason))",
        )
        .bind(&self.source)
        .bind(step)
        .bind(column(|finding| &finding.entity))
        .bind(column(|finding| &finding.item))
        .bind(column(|finding| &finding.reason))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        let done = sqlx::query(
            "UPDATE migration_findings SET accepted_at = coalesce(accepted_at, now()) \
             WHERE source = $1 AND id = ANY($2)",
        )
        .bind(&self.source)
        .bind(ids)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected())
    }

    fn is_durable(&self) -> bool {
        true
    }
}

/// Progress of one run only: for `check` before there is a target, and for tests.
#[derive(Default)]
pub struct MemoryProgress(Mutex<Memory>);

#[derive(Default)]
struct Memory {
    units: BTreeMap<UnitId, Unit>,
    findings: Vec<StoredFinding>,
    last_id: i64,
}

impl MemoryProgress {
    fn state(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl Progress for MemoryProgress {
    async fn unit(&self, id: &UnitId) -> Result<Option<Unit>, ProgressError> {
        Ok(self.state().units.get(id).cloned())
    }

    async fn units(&self, entity: &str) -> Result<BTreeMap<String, Unit>, ProgressError> {
        let state = self.state();
        let units = state.units.iter().filter(|(id, _)| id.entity == entity);
        Ok(units
            .map(|(id, unit)| (id.unit.clone(), unit.clone()))
            .collect())
    }

    async fn save(
        &self,
        id: &UnitId,
        unit: &Unit,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError> {
        let mut state = self.state();
        state.units.insert(id.clone(), unit.clone());
        for finding in findings {
            let old = state
                .findings
                .iter_mut()
                .find(|old| old.step == step && old.finding.key() == finding.key());
            if let Some(old) = old {
                let worse = finding.severity == Severity::Blocker
                    && old.finding.severity != Severity::Blocker;
                if finding.count > old.finding.count || worse {
                    old.accepted_at = None;
                }
                old.finding = finding.clone();
                continue;
            }
            state.last_id += 1;
            let stored = StoredFinding {
                id: state.last_id,
                step: step.into(),
                finding: finding.clone(),
                accepted_at: None,
            };
            state.findings.push(stored);
        }
        Ok(())
    }

    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError> {
        let keep = |id: &UnitId| !entities.contains(&id.entity.as_str());
        self.state().units.retain(|id, _| keep(id));
        Ok(())
    }

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError> {
        Ok(self.state().findings.clone())
    }

    async fn retain_findings(&self, step: &str, keep: &[Finding]) -> Result<(), ProgressError> {
        let solved = |old: &StoredFinding| {
            old.step == step && !keep.iter().any(|new| new.key() == old.finding.key())
        };
        self.state().findings.retain(|old| !solved(old));
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        let mut state = self.state();
        let mut done = 0;
        for finding in &mut state.findings {
            if ids.contains(&finding.id) {
                finding.accepted_at.get_or_insert_with(Utc::now);
                done += 1;
            }
        }
        Ok(done)
    }

    fn is_durable(&self) -> bool {
        false
    }
}
