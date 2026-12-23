//! What was done and what was found, kept in the target's `migration_units` and
//! `migration_findings`. A run that was interrupted goes on from there.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use sqlx::postgres::{PgPoolOptions, PgRow};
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
    /// looked at again, also if there are as many of them. So must things that are only
    /// known on one side: nobody can tell whether they are the same.
    fn covers(&self, now: &Self) -> bool {
        now.severity <= self.severity
            && match (self.ids, now.ids) {
                (None, None) => now.count <= self.count,
                (accepted, now) => accepted == now,
            }
    }
}

/// Sum over the parts of a finding. Parts can be put in and taken out in any order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Total {
    parts: i64,
    blockers: i64,
    warnings: i64,
    without_ids: i64,
    count: i64,
    ids: u64,
}

impl Total {
    fn change(&mut self, part: &Extent, by: i64) {
        self.parts += by;
        self.blockers += by * i64::from(part.severity == Severity::Blocker);
        self.warnings += by * i64::from(part.severity == Severity::Warning);
        self.without_ids += by * i64::from(part.ids.is_none());
        self.count = self.count.wrapping_add(part.count.wrapping_mul(by));
        let ids = part.ids.map_or(0, |ids| ids.0);
        self.ids = if by > 0 {
            self.ids.wrapping_add(ids)
        } else {
            self.ids.wrapping_sub(ids)
        };
    }

    /// A unit has now `new` where it had `old`.
    fn replace(&mut self, old: Option<&Extent>, new: Option<&Extent>) {
        if let Some(old) = old {
            self.change(old, -1);
        }
        if let Some(new) = new {
            self.change(new, 1);
        }
    }

    /// The worst part decides how severe the finding is.
    fn extent(&self) -> Extent {
        let severity = match (self.blockers, self.warnings) {
            (0, 0) => Severity::Info,
            (0, _) => Severity::Warning,
            _ => Severity::Blocker,
        };
        Extent {
            severity,
            count: self.count,
            ids: (self.without_ids == 0).then_some(Fingerprint(self.ids)),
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredFinding {
    pub id: i64,
    pub step: String,
    #[serde(flatten)]
    pub finding: Finding,
    pub accepted_at: Option<DateTime<Utc>>,
}

impl StoredFinding {
    fn new(
        id: i64,
        step: String,
        name: &Finding,
        total: &Total,
        accepted: Option<(Extent, DateTime<Utc>)>,
    ) -> Self {
        let now = total.extent();
        let accepted = accepted.filter(|(accepted, _)| accepted.covers(&now));
        Self {
            id,
            step,
            finding: Finding {
                severity: now.severity,
                count: now.count,
                ids: now.ids,
                ..name.clone()
            },
            accepted_at: accepted.map(|(_, at)| at),
        }
    }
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

/// Without what the database says: that can hold data.
pub fn describe(error: &sqlx::Error) -> String {
    match error {
        sqlx::Error::Database(database) => {
            let code = database.code().unwrap_or_default();
            format!("error {code}")
        }
        sqlx::Error::Configuration(_) => "the address is not valid".into(),
        sqlx::Error::PoolTimedOut => "no connection".into(),
        sqlx::Error::Io(error) => error.kind().to_string(),
        _ => "unexpected answer".into(),
    }
}

impl From<sqlx::Error> for ProgressError {
    fn from(error: sqlx::Error) -> Self {
        Self::Target(describe(&error))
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

    /// Removes the units of the entities, to start again. What they have found stays
    /// until each of them is saved again or the step is done: until then nobody knows
    /// better.
    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError>;

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError>;

    /// To be called when a step is done. What units have found that no longer exist is
    /// solved.
    async fn finish(&self, step: &str) -> Result<(), ProgressError>;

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
        clickhouse_is_ours(config, target).await?;
        Ok(Some(Self::new(pool, &config.source_name)))
    }

    pub fn new(pool: PgPool, source: &str) -> Self {
        Self {
            pool,
            source: source.to_owned(),
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn source(&self) -> &str {
        &self.source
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

    async fn save_findings(
        &self,
        transaction: &mut Transaction<'_, Postgres>,
        id: &UnitId,
        step: &str,
        findings: &[Finding],
    ) -> Result<(), ProgressError> {
        let rows = sqlx::query(
            "SELECT f.id, f.step, f.entity, f.item, f.reason, p.severity, p.count, \
             p.ids::text AS ids FROM migration_finding_parts p \
             JOIN migration_findings f ON f.id = p.finding_id \
             WHERE f.source = $1 AND p.entity = $2 AND p.unit = $3",
        )
        .bind(&self.source)
        .bind(&id.entity)
        .bind(&id.unit)
        .fetch_all(&mut **transaction)
        .await?;
        let mut old = BTreeMap::new();
        for row in &rows {
            let extent = read_extent(row)?;
            let name = Finding {
                severity: extent.severity,
                entity: row.try_get("entity")?,
                item: row.try_get("item")?,
                reason: row.try_get("reason")?,
                count: 0,
                ids: None,
            };
            let key = name.key(row.try_get("step")?);
            old.insert(key, (row.try_get::<i64, _>("id")?, extent));
        }
        let new = by_key(step, findings);
        // In the order of the key, so that two units cannot wait for each other.
        let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        for key in keys {
            let before = old.get(key);
            let after = new.get(key);
            let finding = if let Some((finding, _)) = after {
                // This also locks the row, so the sums hold what others have saved.
                let row: (i64,) = sqlx::query_as(
                    "INSERT INTO migration_findings (source, step, severity, entity, item, \
                     reason, count) VALUES ($1, $2, 'info', $3, $4, $5, 0) \
                     ON CONFLICT (source, step, entity, item, reason) \
                     DO UPDATE SET source = excluded.source RETURNING id",
                )
                .bind(&self.source)
                .bind(step)
                .bind(&finding.entity)
                .bind(&finding.item)
                .bind(&finding.reason)
                .fetch_one(&mut **transaction)
                .await?;
                row.0
            } else {
                before.map_or(0, |(finding, _)| *finding)
            };
            change_part(
                transaction,
                finding,
                id,
                before.map(|before| &before.1),
                after.map(|after| &after.1),
            )
            .await?;
        }
        Ok(())
    }

    /// Only one command at a time may work on a source with this progress table. Waits a
    /// moment for one that is just ending.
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

/// The ClickHouse of the target must not be the source: one server can have two addresses,
/// so its tables decide.
async fn clickhouse_is_ours(
    config: &Config,
    target: &app_core::config::Config,
) -> Result<(), ProgressError> {
    /// Every PostHog has some of these, and we never make one.
    const POSTHOG: [&str; 9] = [
        "sharded_events",
        "infi_clickhouse_orm_migrations",
        "person",
        "person_distinct_id",
        "person_distinct_id2",
        "person_distinct_id_overrides",
        "person_static_cohort",
        "session_replay_events",
        "sharded_session_replay_events",
    ];
    let (ours, source) = (&target.clickhouse, &config.clickhouse);
    let address = |url: &str| url.trim_end_matches('/').to_ascii_lowercase();
    if address(&ours.url) == address(&source.url) && ours.database == source.database {
        return Err(ProgressError::WrongTarget("CLICKHOUSE_URL is the source"));
    }
    // Without what it says: that can hold data.
    let failed = |error: app_core::clickhouse::Error| {
        let what = match error {
            app_core::clickhouse::Error::Unreachable(_) => "is not reachable".to_owned(),
            app_core::clickhouse::Error::Rejected { code, .. } => format!("answers error {code}"),
            _ => "gives an unexpected answer".to_owned(),
        };
        ProgressError::Target(format!("ClickHouse {what}"))
    };
    #[derive(Deserialize)]
    struct Row {
        posthog: u64,
    }
    let client = app_core::clickhouse::ClickHouse::new(ours.clone()).map_err(failed)?;
    let rows: Vec<Row> = client
        .statement(
            "SELECT count() AS posthog FROM system.tables \
             WHERE database = currentDatabase() AND has({names:Array(String)}, name)",
        )
        .param_array("names", POSTHOG)
        .timeout(std::time::Duration::from_secs(20))
        .rows()
        .await
        .map_err(failed)?;
    if rows.iter().any(|row| row.posthog > 0) {
        return Err(ProgressError::WrongTarget(
            "the target ClickHouse holds tables of PostHog, so it looks like the source",
        ));
    }
    Ok(())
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

fn number_of(text: Option<String>) -> Option<u64> {
    text.and_then(|text| text.parse().ok())
}

/// From the columns `severity`, `count` and `ids`, the last one as text.
fn read_extent(row: &PgRow) -> Result<Extent, sqlx::Error> {
    Ok(Extent {
        severity: Severity::parse(row.try_get("severity")?),
        count: row.try_get("count")?,
        ids: number_of(row.try_get("ids")?).map(Fingerprint),
    })
}

fn read_total(row: &PgRow) -> Result<Total, sqlx::Error> {
    Ok(Total {
        parts: row.try_get("parts")?,
        blockers: row.try_get("blockers")?,
        warnings: row.try_get("warnings")?,
        without_ids: row.try_get("without_ids")?,
        count: row.try_get("count")?,
        ids: number_of(row.try_get("ids")?).unwrap_or_default(),
    })
}

/// Replaces the part that a unit has in a finding, together with the sums. A finding
/// that no unit has is solved.
async fn change_part(
    transaction: &mut Transaction<'_, Postgres>,
    finding: i64,
    id: &UnitId,
    before: Option<&Extent>,
    after: Option<&Extent>,
) -> Result<(), ProgressError> {
    let row = sqlx::query(
        "SELECT parts, blockers, warnings, without_ids, count, ids::text AS ids \
         FROM migration_findings WHERE id = $1 FOR UPDATE",
    )
    .bind(finding)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(row) = row else { return Ok(()) };
    let mut total = read_total(&row)?;
    total.replace(before, after);
    if total.parts <= 0 {
        // With its parts and its acceptance.
        sqlx::query("DELETE FROM migration_findings WHERE id = $1")
            .bind(finding)
            .execute(&mut **transaction)
            .await?;
        return Ok(());
    }
    sqlx::query(
        "UPDATE migration_findings SET parts = $2, blockers = $3, warnings = $4, \
         without_ids = $5, count = $6, ids = $7::text::numeric, severity = $8 WHERE id = $1",
    )
    .bind(finding)
    .bind(total.parts)
    .bind(total.blockers)
    .bind(total.warnings)
    .bind(total.without_ids)
    .bind(total.count)
    .bind(total.ids.to_string())
    .bind(total.extent().severity.as_str())
    .execute(&mut **transaction)
    .await?;
    if let Some(part) = after {
        sqlx::query(
            "INSERT INTO migration_finding_parts (finding_id, entity, unit, severity, count, ids) \
             VALUES ($1, $2, $3, $4, $5, $6::text::numeric) \
             ON CONFLICT (finding_id, entity, unit) DO UPDATE SET severity = excluded.severity, \
             count = excluded.count, ids = excluded.ids",
        )
        .bind(finding)
        .bind(&id.entity)
        .bind(&id.unit)
        .bind(part.severity.as_str())
        .bind(part.count)
        .bind(part.ids.map(|ids| ids.0.to_string()))
        .execute(&mut **transaction)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM migration_finding_parts \
             WHERE finding_id = $1 AND entity = $2 AND unit = $3",
        )
        .bind(finding)
        .bind(&id.entity)
        .bind(&id.unit)
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

const UNIT_COLUMNS: &str = "unit, cursor, rows_read, rows_written, rows_skipped, \
     checksum::text AS checksum, completed_at";

fn read_unit(row: &PgRow) -> Result<(String, Unit), sqlx::Error> {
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
            "SELECT f.id, f.step, f.entity, f.item, f.reason, f.parts, f.blockers, f.warnings, \
             f.without_ids, f.count, f.ids::text AS ids, f.accepted_at, \
             a.severity AS accepted_severity, a.count AS accepted_count, \
             a.ids::text AS accepted_ids \
             FROM migration_findings f LEFT JOIN migration_acceptances a ON a.finding_id = f.id \
             WHERE f.source = $1 ORDER BY f.id",
        )
        .bind(&self.source)
        .fetch_all(&self.pool)
        .await?;
        let rows = rows.iter().map(|row| {
            let severity: Option<String> = row.try_get("accepted_severity")?;
            let accepted = match severity {
                Some(severity) => Some(Extent {
                    severity: Severity::parse(&severity),
                    count: row.try_get("accepted_count")?,
                    ids: number_of(row.try_get("accepted_ids")?).map(Fingerprint),
                }),
                None => None,
            };
            let name = Finding {
                severity: Severity::Info,
                entity: row.try_get("entity")?,
                item: row.try_get("item")?,
                reason: row.try_get("reason")?,
                count: 0,
                ids: None,
            };
            let accepted = accepted.zip(row.try_get("accepted_at")?);
            Ok(StoredFinding::new(
                row.try_get("id")?,
                row.try_get("step")?,
                &name,
                &read_total(row)?,
                accepted,
            ))
        });
        Ok(rows.collect::<Result<_, sqlx::Error>>()?)
    }

    async fn finish(&self, step: &str) -> Result<(), ProgressError> {
        let mut transaction = self.pool.begin().await?;
        let gone = sqlx::query(
            "SELECT p.finding_id, p.entity, p.unit, p.severity, p.count, p.ids::text AS ids \
             FROM migration_finding_parts p JOIN migration_findings f ON f.id = p.finding_id \
             WHERE f.source = $1 AND f.step = $2 AND NOT EXISTS (SELECT 1 FROM migration_units u \
               WHERE u.source = f.source AND u.entity = p.entity AND u.unit = p.unit) \
             ORDER BY p.finding_id",
        )
        .bind(&self.source)
        .bind(step)
        .fetch_all(&mut *transaction)
        .await?;
        for row in &gone {
            let id = UnitId::new(
                row.try_get::<String, _>("entity")?,
                row.try_get::<String, _>("unit")?,
            );
            let finding = row.try_get("finding_id")?;
            let part = read_extent(row)?;
            change_part(&mut transaction, finding, &id, Some(&part), None).await?;
        }
        transaction.commit().await?;
        // For whoever reads the table itself.
        let findings = self.findings().await?;
        let open = findings.iter().filter(|found| found.accepted_at.is_none());
        sqlx::query(
            "UPDATE migration_findings SET accepted_at = NULL \
             WHERE id = ANY($1) AND accepted_at IS NOT NULL",
        )
        .bind(open.map(|found| found.id).collect::<Vec<_>>())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        // What is stored now is accepted, also if it has changed since it was shown last:
        // the lock of the command keeps others from changing it meanwhile.
        let done = sqlx::query(
            "INSERT INTO migration_acceptances (finding_id, severity, count, ids) \
             SELECT id, severity, count, CASE WHEN without_ids = 0 THEN ids END \
             FROM migration_findings WHERE source = $1 AND id = ANY($2) \
             ON CONFLICT (finding_id) DO UPDATE SET severity = excluded.severity, \
             count = excluded.count, ids = excluded.ids",
        )
        .bind(&self.source)
        .bind(ids)
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "UPDATE migration_findings SET accepted_at = now() WHERE source = $1 AND id = ANY($2)",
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

/// Progress of one run only: for `check` before there is a target, and for tests. The
/// rules are the same: [`Total`], [`Extent::covers`] and [`by_key`] decide in both.
#[derive(Default)]
pub struct MemoryProgress(Mutex<Memory>);

#[derive(Default)]
struct Memory {
    units: BTreeMap<UnitId, Unit>,
    /// By key.
    findings: BTreeMap<String, Remembered>,
    last_id: i64,
}

struct Remembered {
    id: i64,
    step: String,
    name: Finding,
    parts: BTreeMap<UnitId, Extent>,
    total: Total,
    accepted: Option<(Extent, DateTime<Utc>)>,
}

impl Remembered {
    fn change_part(&mut self, id: &UnitId, after: Option<Extent>) {
        let before = match after {
            Some(part) => self.parts.insert(id.clone(), part),
            None => self.parts.remove(id),
        };
        self.total.replace(before.as_ref(), after.as_ref());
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
        let Memory {
            units,
            findings: known,
            last_id,
        } = &mut *state;
        units.insert(id.clone(), unit.clone());
        let new = by_key(step, findings);
        for (key, old) in known.iter_mut() {
            if !new.contains_key(key) {
                old.change_part(id, None);
            }
        }
        for (key, (name, extent)) in new {
            let finding = known.entry(key).or_insert_with(|| {
                *last_id += 1;
                Remembered {
                    id: *last_id,
                    step: step.into(),
                    name,
                    parts: BTreeMap::new(),
                    total: Total::default(),
                    accepted: None,
                }
            });
            finding.change_part(id, Some(extent));
        }
        known.retain(|_, finding| finding.total.parts > 0);
        Ok(())
    }

    async fn forget(&self, entities: &[&str]) -> Result<(), ProgressError> {
        let forgotten = |id: &UnitId| entities.contains(&id.entity.as_str());
        self.state().units.retain(|id, _| !forgotten(id));
        Ok(())
    }

    async fn findings(&self) -> Result<Vec<StoredFinding>, ProgressError> {
        let state = self.state();
        let findings = state.findings.values().map(|finding| {
            StoredFinding::new(
                finding.id,
                finding.step.clone(),
                &finding.name,
                &finding.total,
                finding.accepted,
            )
        });
        let mut findings: Vec<StoredFinding> = findings.collect();
        findings.sort_by_key(|finding| finding.id);
        Ok(findings)
    }

    async fn finish(&self, step: &str) -> Result<(), ProgressError> {
        let mut state = self.state();
        let Memory {
            units, findings, ..
        } = &mut *state;
        for finding in findings.values_mut().filter(|old| old.step == step) {
            let parts = finding.parts.keys();
            let gone: Vec<UnitId> = parts
                .filter(|id| !units.contains_key(id))
                .cloned()
                .collect();
            gone.iter().for_each(|id| finding.change_part(id, None));
        }
        findings.retain(|_, finding| finding.total.parts > 0);
        Ok(())
    }

    async fn accept(&self, ids: &[i64]) -> Result<u64, ProgressError> {
        let mut state = self.state();
        let mut done = 0;
        for finding in state.findings.values_mut() {
            if ids.contains(&finding.id) {
                done += 1;
                finding.accepted = Some((finding.total.extent(), Utc::now()));
            }
        }
        Ok(done)
    }

    fn is_durable(&self) -> bool {
        false
    }
}

/// Why the cutover must not go on. Empty: it may. This is the only place that decides
/// it, for every command.
///
/// `copied` names the entities that must be at the target.
pub async fn obstacles(
    progress: &dyn Progress,
    copied: &[&str],
) -> Result<Vec<String>, ProgressError> {
    let mut out = Vec::new();
    let check = UnitId::new(crate::check::CHECKS, crate::check::RUN);
    let checked = progress.unit(&check).await?;
    if checked.is_none_or(|unit| unit.completed_at.is_none()) {
        out.push("`migrate check` has not run to its end".to_owned());
    }
    for entity in copied {
        let units = progress.units(entity).await?;
        if units.is_empty() {
            out.push(format!("{entity}: nothing is copied yet"));
        }
        let open = units.values().filter(|unit| unit.completed_at.is_none());
        let open = open.count();
        if open > 0 {
            out.push(format!(
                "{entity}: {open} of {} parts are not done",
                units.len()
            ));
        }
        let lost = |unit: &&Unit| {
            unit.completed_at.is_some() && unit.read != unit.written.saturating_add(unit.skipped)
        };
        for (name, unit) in units.iter().filter(|(_, unit)| lost(unit)) {
            out.push(format!(
                "{entity} {name}: read {}, but wrote {} and skipped {}",
                unit.read, unit.written, unit.skipped
            ));
        }
    }
    for found in progress.findings().await? {
        if found.finding.severity == Severity::Blocker && found.accepted_at.is_none() {
            let Finding { entity, item, .. } = &found.finding;
            out.push(format!(
                "#{} is neither solved nor accepted: {entity} [{item}] {}",
                found.id, found.finding.reason
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(severity: Severity, count: i64, ids: Option<u64>) -> Extent {
        Extent {
            severity,
            count,
            ids: ids.map(Fingerprint),
        }
    }

    #[test]
    fn the_worst_part_decides() {
        let blocker = part(Severity::Blocker, 1, Some(u64::MAX));
        let warning = part(Severity::Warning, 2, Some(5));
        let info = part(Severity::Info, 4, None);
        let mut total = Total::default();
        total.replace(None, Some(&blocker));
        total.replace(None, Some(&warning));
        assert_eq!(total.extent(), part(Severity::Blocker, 3, Some(4)));
        total.replace(None, Some(&info));
        assert_eq!(total.extent(), part(Severity::Blocker, 7, None));
        total.replace(Some(&blocker), None);
        total.replace(Some(&info), None);
        assert_eq!(total.extent(), warning);
        total.replace(Some(&warning), None);
        assert_eq!(total, Total::default());
    }

    #[test]
    fn covers_only_what_was_accepted() {
        let known = part(Severity::Warning, 2, Some(1));
        let unknown = part(Severity::Warning, 2, None);
        assert!(known.covers(&known));
        assert!(!known.covers(&part(Severity::Warning, 2, Some(2))));
        assert!(!known.covers(&part(Severity::Blocker, 2, Some(1))));
        assert!(!unknown.covers(&known), "now they are known");
        assert!(!known.covers(&unknown), "now they are not known");
        assert!(unknown.covers(&part(Severity::Info, 1, None)));
        assert!(!unknown.covers(&part(Severity::Warning, 3, None)));
    }
}
