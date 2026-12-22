//! What was done and what was found, kept in the target's `migration_units` and
//! `migration_findings`. A run that was interrupted goes on from there.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Connection as _, PgConnection, PgPool, Postgres, Row as _, Transaction};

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

/// Which things a finding is about, as one number that does not depend on their
/// order. Another set of things gives another number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint(pub u64);

impl Fingerprint {
    pub fn of(ids: impl IntoIterator<Item = impl ToString>) -> Self {
        let mut sum = Self(0);
        for id in ids {
            let hash = Sha256::digest(id.to_string().as_bytes());
            let start = hash.iter().take(8);
            sum = sum.and(Self(start.fold(0, |all, byte| all << 8 | u64::from(*byte))));
        }
        sum
    }

    /// Of both sets together.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self(self.0.wrapping_add(other.0))
    }
}

/// As text, since JSON readers lose digits of large numbers.
impl Serialize for Fingerprint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:016x}", self.0))
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let number = u64::from_str_radix(&text, 16).map_err(serde::de::Error::custom)?;
        Ok(Self(number))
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
    /// None if only the number of things is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Fingerprint>,
}

impl Finding {
    /// Names the finding within its source.
    fn key(&self, step: &str) -> String {
        let mut hash = Sha256::new();
        for part in [step, &self.entity, &self.item, &self.reason] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let hash = hash.finalize();
        hash.iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// The part of a finding that one unit found, or what the operator accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Extent {
    severity: Severity,
    count: i64,
    ids: Option<Fingerprint>,
}

impl Extent {
    fn of(finding: &Finding) -> Self {
        Self {
            severity: finding.severity,
            count: finding.count,
            ids: finding.ids,
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            severity: self.severity.max(other.severity),
            count: self.count.saturating_add(other.count),
            ids: self.ids.zip(other.ids).map(|(a, b)| a.and(b)),
        }
    }

    /// Whether accepting `self` also covers `now`. Other things than before must be
    /// looked at again, also if there are as many of them.
    fn covers(&self, now: &Self) -> bool {
        now.severity <= self.severity
            && match (self.ids, now.ids) {
                (Some(accepted), Some(now)) => accepted == now,
                _ => now.count <= self.count,
            }
    }
}

/// Findings of one unit by key. The same finding twice is one with the sum.
fn by_key(step: &str, findings: &[Finding]) -> BTreeMap<String, (Finding, Extent)> {
    let mut out: BTreeMap<String, (Finding, Extent)> = BTreeMap::new();
    for finding in findings {
        let extent = Extent::of(finding);
        out.entry(finding.key(step))
            .and_modify(|(_, sum)| *sum = sum.and(extent))
            .or_insert_with(|| (finding.clone(), extent));
    }
    out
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
    #[error("another `migrate` command is running for this source; wait for it or stop it")]
    InUse,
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

    /// Stores the unit and its findings together. The count of a finding is the sum
    /// over all units that have it, and saving a unit again replaces its part. An
    /// acceptance no longer counts once the finding is about other things, or about
    /// more of them if only their number is known.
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
        self.save_findings(transaction, id, step, findings).await
    }

    /// The parts of each finding are rows of `migration_units` too: entity
    /// `finding:<key>`, one per unit. `unit_findings` says which ones a unit has.
    async fn save_findings(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        id: &UnitId,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError> {
        let unit = format!("{}/{}", id.entity, id.unit);
        let old: Option<Option<Value>> = sqlx::query_scalar(
            "SELECT cursor FROM migration_units \
             WHERE source = $1 AND entity = 'unit_findings' AND unit = $2",
        )
        .bind(&self.source)
        .bind(&unit)
        .fetch_optional(&mut **transaction)
        .await?;
        let old: Vec<String> = old
            .flatten()
            .and_then(|list| serde_json::from_value(list).ok())
            .unwrap_or_default();
        // In the order of the key, so that two units cannot wait for each other.
        let new = by_key(step, findings);
        let mut keys: Vec<&String> = new.keys().chain(&old).collect();
        keys.sort();
        keys.dedup();
        if keys.is_empty() {
            return Ok(());
        }
        for key in keys {
            let entity = format!("finding:{key}");
            if let Some((finding, extent)) = new.get(key) {
                // This locks the row, so the sum below sees what others have saved.
                sqlx::query(
                    "INSERT INTO migration_findings (source, step, severity, entity, item, \
                     reason, count) VALUES ($1, $2, $3, $4, $5, $6, $7) \
                     ON CONFLICT (source, step, entity, item, reason) \
                     DO UPDATE SET severity = excluded.severity",
                )
                .bind(&self.source)
                .bind(step)
                .bind(extent.severity.as_str())
                .bind(&finding.entity)
                .bind(&finding.item)
                .bind(&finding.reason)
                .bind(extent.count)
                .execute(&mut **transaction)
                .await?;
                // Names the finding again, for a unit that no longer has it.
                let mut part = serde_json::to_value(extent).unwrap_or_default();
                part["name"] = serde_json::json!([finding.entity, finding.item, finding.reason]);
                self.note(transaction, &entity, &unit, &part).await?;
            } else {
                sqlx::query(
                    "DELETE FROM migration_findings f USING migration_units u \
                     WHERE u.source = $1 AND u.entity = $2 AND u.unit = $3 \
                     AND f.source = $1 AND f.step = $4 AND f.entity = u.cursor->'name'->>0 \
                     AND f.item = u.cursor->'name'->>1 AND f.reason = u.cursor->'name'->>2 \
                     AND NOT EXISTS (SELECT 1 FROM migration_units o \
                       WHERE o.source = $1 AND o.entity = $2 AND o.unit <> $3)",
                )
                .bind(&self.source)
                .bind(&entity)
                .bind(&unit)
                .bind(step)
                .execute(&mut **transaction)
                .await?;
                sqlx::query(
                    "UPDATE migration_units SET cursor = cursor || '{\"count\": 0}' \
                     WHERE source = $1 AND entity = $2 AND unit = $3",
                )
                .bind(&self.source)
                .bind(&entity)
                .bind(&unit)
                .execute(&mut **transaction)
                .await?;
            }
            sqlx::query(
                "UPDATE migration_findings f SET count = s.count FROM \
                 (SELECT sum((cursor->>'count')::numeric)::bigint AS count, \
                  (array_agg(cursor->'name'))[1] AS name FROM migration_units \
                  WHERE source = $1 AND entity = $2) s \
                 WHERE f.source = $1 AND f.step = $3 AND f.entity = s.name->>0 \
                 AND f.item = s.name->>1 AND f.reason = s.name->>2",
            )
            .bind(&self.source)
            .bind(&entity)
            .bind(step)
            .execute(&mut **transaction)
            .await?;
            if !new.contains_key(key) {
                sqlx::query(
                    "DELETE FROM migration_units WHERE source = $1 AND entity = $2 AND unit = $3",
                )
                .bind(&self.source)
                .bind(&entity)
                .bind(&unit)
                .execute(&mut **transaction)
                .await?;
            }
        }
        let keys = serde_json::json!(new.keys().collect::<Vec<_>>());
        self.note(transaction, "unit_findings", &unit, &keys).await
    }

    /// Keeps a value of our own beside the units.
    async fn note(
        &self,
        connection: &mut PgConnection,
        entity: &str,
        unit: &str,
        value: &Value,
    ) -> Result<(), ProgressError> {
        sqlx::query(
            "INSERT INTO migration_units (source, entity, unit, cursor) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (source, entity, unit) \
             DO UPDATE SET cursor = excluded.cursor, updated_at = now()",
        )
        .bind(&self.source)
        .bind(entity)
        .bind(unit)
        .bind(value)
        .execute(connection)
        .await?;
        Ok(())
    }

    /// What is known of each finding now, and what was accepted, by key.
    async fn extents(
        &self,
    ) -> Result<(BTreeMap<String, Extent>, BTreeMap<String, Extent>), ProgressError> {
        let rows: Vec<(String, String, Value)> = sqlx::query_as(
            "SELECT entity, unit, cursor FROM migration_units WHERE source = $1 \
             AND (entity = 'accepted' OR entity LIKE 'finding:%') AND cursor IS NOT NULL",
        )
        .bind(&self.source)
        .fetch_all(&self.pool)
        .await?;
        let (mut now, mut accepted): (BTreeMap<String, Extent>, BTreeMap<String, Extent>) =
            Default::default();
        for (entity, unit, cursor) in rows {
            let Ok(extent) = serde_json::from_value::<Extent>(cursor) else {
                continue;
            };
            if let Some(key) = entity.strip_prefix("finding:") {
                now.entry(key.to_owned())
                    .and_modify(|sum| *sum = sum.and(extent))
                    .or_insert(extent);
            } else {
                accepted.insert(unit, extent);
            }
        }
        Ok((now, accepted))
    }

    /// Only one command at a time may work on a source with this progress table. Waits a moment for one that
    /// is just ending.
    pub async fn lock(&self) -> Result<RunLock, ProgressError> {
        let mut connection = self.pool.acquire().await?.detach();
        let key = format!("migrate {}", self.source);
        for attempt in 0..10 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            let locked: bool = sqlx::query_scalar(
                "SELECT pg_try_advisory_lock(hashtextextended($1, \
                     'migration_units'::regclass::oid::bigint))",
            )
            .bind(&key)
            .fetch_one(&mut connection)
            .await?;
            if locked {
                return Ok(RunLock(connection));
            }
        }
        Err(ProgressError::InUse)
    }
}

/// Held for as long as a command runs. The server also frees it when we are gone.
pub struct RunLock(PgConnection);

impl RunLock {
    pub async fn release(mut self) {
        let done = sqlx::query("SELECT pg_advisory_unlock_all()").execute(&mut self.0);
        // If that fails, closing the connection frees it.
        let _ = done.await;
        let _ = self.0.close().await;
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
        // What these units found counts no more. The findings stay until the next run
        // is done, with what was accepted.
        sqlx::query(
            "DELETE FROM migration_units WHERE source = $1 \
             AND (entity = 'unit_findings' OR entity LIKE 'finding:%') \
             AND split_part(unit, '/', 1) = ANY($2)",
        )
        .bind(&self.source)
        .bind(entities)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError> {
        let (now, accepted) = self.extents().await?;
        let rows = sqlx::query(
            "SELECT id, step, severity, entity, item, reason, count, accepted_at \
             FROM migration_findings WHERE source = $1 ORDER BY id",
        )
        .bind(&self.source)
        .fetch_all(&self.pool)
        .await?;
        let rows = rows.iter().map(|row| {
            let step: String = row.try_get("step")?;
            let mut finding = Finding {
                severity: Severity::parse(row.try_get("severity")?),
                entity: row.try_get("entity")?,
                item: row.try_get("item")?,
                reason: row.try_get("reason")?,
                count: row.try_get("count")?,
                ids: None,
            };
            let key = finding.key(&step);
            finding.ids = now.get(&key).and_then(|extent| extent.ids);
            let accepted_at: Option<DateTime<Utc>> = row.try_get("accepted_at")?;
            let covered = accepted
                .get(&key)
                .is_some_and(|accepted| accepted.covers(&Extent::of(&finding)));
            Ok(StoredFinding {
                id: row.try_get("id")?,
                step,
                finding,
                accepted_at: accepted_at.filter(|_| covered),
            })
        });
        Ok(rows.collect::<Result<_, sqlx::Error>>()?)
    }

    async fn retain_findings(&self, step: &str, keep: &[Finding]) -> Result<(), ProgressError> {
        let keep: BTreeSet<String> = keep.iter().map(|finding| finding.key(step)).collect();
        let (mut solved, mut reopened, mut keys) = (Vec::new(), Vec::new(), Vec::new());
        for old in self.findings().await? {
            let key = old.finding.key(step);
            if old.step == step && !keep.contains(&key) {
                solved.push(old.id);
                keys.push(key);
            } else if old.accepted_at.is_none() {
                reopened.push(old.id);
            }
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM migration_findings WHERE source = $1 AND id = ANY($2)")
            .bind(&self.source)
            .bind(&solved)
            .execute(&mut *transaction)
            .await?;
        // For whoever reads the table itself.
        sqlx::query(
            "UPDATE migration_findings SET accepted_at = NULL WHERE source = $1 \
             AND id = ANY($2) AND accepted_at IS NOT NULL",
        )
        .bind(&self.source)
        .bind(&reopened)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "DELETE FROM migration_units WHERE source = $1 AND (entity = 'accepted' \
             AND unit = ANY($2) OR entity = ANY($3))",
        )
        .bind(&self.source)
        .bind(&keys)
        .bind(
            keys.iter()
                .map(|key| format!("finding:{key}"))
                .collect::<Vec<_>>(),
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        let findings = self.findings().await?;
        let mut done = 0;
        let mut transaction = self.pool.begin().await?;
        for finding in findings.iter().filter(|finding| ids.contains(&finding.id)) {
            done += 1;
            if finding.accepted_at.is_some() {
                continue;
            }
            let extent = serde_json::to_value(Extent::of(&finding.finding)).unwrap_or_default();
            let key = finding.finding.key(&finding.step);
            self.note(&mut transaction, "accepted", &key, &extent)
                .await?;
            sqlx::query(
                "UPDATE migration_findings SET accepted_at = now() WHERE source = $1 AND id = $2",
            )
            .bind(&self.source)
            .bind(finding.id)
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        Ok(done)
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
    /// By key of the finding and name of the unit.
    parts: BTreeMap<String, BTreeMap<UnitId, Extent>>,
    accepted: BTreeMap<String, Extent>,
    last_id: i64,
}

impl Memory {
    /// Takes what one unit found out of the sums.
    fn remove_part(&mut self, unit: &UnitId) {
        for units in self.parts.values_mut() {
            units.remove(unit);
        }
    }

    fn sum(&self, key: &str) -> Option<Extent> {
        let units = self.parts.get(key)?;
        units.values().copied().reduce(Extent::and)
    }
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
        let old: Vec<String> = state
            .parts
            .iter()
            .filter(|(_, units)| units.contains_key(id))
            .map(|(key, _)| key.clone())
            .collect();
        state.remove_part(id);
        for (key, (finding, extent)) in by_key(step, findings) {
            state
                .parts
                .entry(key.clone())
                .or_default()
                .insert(id.clone(), extent);
            let known = |old: &StoredFinding| old.finding.key(&old.step) == key;
            if !state.findings.iter().any(known) {
                state.last_id += 1;
                let stored = StoredFinding {
                    id: state.last_id,
                    step: step.into(),
                    finding,
                    accepted_at: None,
                };
                state.findings.push(stored);
            }
        }
        // Solved in this unit, and no other one has it.
        let solved: Vec<String> = old
            .into_iter()
            .filter(|key| state.sum(key).is_none())
            .collect();
        state
            .findings
            .retain(|old| !solved.contains(&old.finding.key(&old.step)));
        Ok(())
    }

    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError> {
        let keep = |id: &UnitId| !entities.contains(&id.entity.as_str());
        let mut state = self.state();
        state.units.retain(|id, _| keep(id));
        for units in state.parts.values_mut() {
            units.retain(|id, _| keep(id));
        }
        Ok(())
    }

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError> {
        let state = self.state();
        let findings = state.findings.iter().cloned().map(|mut stored| {
            let key = stored.finding.key(&stored.step);
            if let Some(sum) = state.sum(&key) {
                stored.finding.severity = sum.severity;
                stored.finding.count = sum.count;
                stored.finding.ids = sum.ids;
            }
            let now = Extent::of(&stored.finding);
            let covered = state.accepted.get(&key).is_some_and(|old| old.covers(&now));
            stored.accepted_at = stored.accepted_at.filter(|_| covered);
            stored
        });
        Ok(findings.collect())
    }

    async fn retain_findings(&self, step: &str, keep: &[Finding]) -> Result<(), ProgressError> {
        let keep: BTreeSet<String> = keep.iter().map(|finding| finding.key(step)).collect();
        let solved =
            |old: &StoredFinding| old.step == step && !keep.contains(&old.finding.key(step));
        self.state().findings.retain(|old| !solved(old));
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        let findings = self.findings().await?;
        let mut state = self.state();
        let mut done = 0;
        for finding in findings.iter().filter(|finding| ids.contains(&finding.id)) {
            done += 1;
            let key = finding.finding.key(&finding.step);
            state.accepted.insert(key, Extent::of(&finding.finding));
            if let Some(old) = state.findings.iter_mut().find(|old| old.id == finding.id) {
                old.accepted_at.get_or_insert_with(Utc::now);
            }
        }
        Ok(done)
    }

    fn is_durable(&self) -> bool {
        false
    }
}
