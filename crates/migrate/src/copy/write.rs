//! Writes rows into a table of the target, and keeps what somebody changed there.
//!
//! For each column that was written, `migration_copied` has a hash. If the column no
//! longer matches it, somebody changed it here, and it stays. Everything of one page is in
//! one transaction, together with the place where the next page starts.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::DateTime;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::{AssertSqlSafe, Connection as _, PgConnection, Row as _};

use super::CopyError;
use crate::progress::{Finding, Severity, TargetProgress};
use crate::report::Found;

pub type Row = Map<String, Value>;

/// What happens to a row that is no longer at the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// Removed here too, unless somebody has changed it.
    Remove,
    /// Too much hangs on it: only told.
    Tell,
    /// The entity is only a few columns of rows that another one copies.
    Ignore,
}

/// What to do without the row that a column names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The row is left out.
    Always,
    /// The row is left out, but the column can be null.
    IfGiven,
    /// The column gets null.
    Never,
}

/// A column that names a row of another table.
pub struct Ref {
    pub column: &'static str,
    pub table: &'static str,
    /// Column and type there.
    pub to: (&'static str, &'static str),
    pub need: Need,
}

pub struct Target {
    /// Names the rows in reports and in `migration_units`.
    pub entity: &'static str,
    pub table: &'static str,
    /// Columns that say which row it is. With a `?` in front it can be null.
    pub key: &'static [&'static str],
    pub refs: &'static [Ref],
    pub gone: Gone,
    /// A row that was made here with the same key is the same thing, such as a
    /// definition of an event: it gets what it lacks.
    pub adopt: bool,
    /// Columns that must be the same for that.
    pub same: &'static [&'static str],
    /// Columns that change by mere use. Nobody has to know that they stay.
    pub quiet: &'static [&'static str],
    /// False for rows that are only added, and never changed or removed.
    pub track: bool,
}

impl Target {
    /// How many rows were copied and are not there any more.
    pub async fn missing(&self, target: &TargetProgress) -> Result<i64, CopyError> {
        let sql = format!(
            "SELECT count(*) FROM migration_copied c WHERE c.source = $1 AND c.entity = $2 \
             AND NOT EXISTS (SELECT 1 FROM {0} t, jsonb_populate_record(null::{0}, c.key::jsonb) k \
             WHERE {1})",
            quoted(self.table),
            same_key(self)
        );
        let count = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(target.source())
            .bind(self.entity)
            .fetch_one(target.pool())
            .await?;
        Ok(count)
    }

    /// Rows that are not as they were written, by column. Only reads.
    pub async fn changed(
        &self,
        target: &TargetProgress,
    ) -> Result<BTreeMap<String, Vec<String>>, CopyError> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let sql = format!(
            "SELECT c.key, c.columns, (SELECT to_jsonb(t)::text FROM {0} t, \
                 jsonb_populate_record(null::{0}, c.key::jsonb) k WHERE {1} LIMIT 1) \
             FROM migration_copied c WHERE c.source = $1 AND c.entity = $2 AND c.key > $3 \
             ORDER BY c.key LIMIT 1000",
            quoted(self.table),
            same_key(self)
        );
        let mut after = String::new();
        loop {
            let page: Vec<(String, Value, Option<String>)> =
                sqlx::query_as(AssertSqlSafe(sql.clone()))
                    .bind(target.source())
                    .bind(self.entity)
                    .bind(&after)
                    .fetch_all(target.pool())
                    .await?;
            let Some(last) = page.last() else { break };
            after.clone_from(&last.0);
            for (key, columns, row) in page {
                // `missing` counts those that are not there.
                let Some(row) = row else { continue };
                let row = parse(&row)?;
                for (name, written) in columns.as_object().into_iter().flatten() {
                    if *written != json!(hash(row.get(name).unwrap_or(&Value::Null))) {
                        out.entry(name.clone()).or_default().push(short_key(&key));
                    }
                }
            }
        }
        Ok(out)
    }
}

/// `{"id":5}` as `5`.
fn short_key(key: &str) -> String {
    let parts = parse(key).unwrap_or_default();
    let parts: Vec<String> = parts.values().map(super::row::plain).collect();
    parts.join("/")
}

/// For the many fields that most tables do not need.
pub const PLAIN: Target = Target {
    entity: "",
    table: "",
    key: &["id"],
    refs: &[],
    gone: Gone::Remove,
    adopt: false,
    same: &[],
    quiet: &[],
    track: true,
};

/// Why something was not copied, or not as it was. One text for each kind.
#[derive(Default)]
pub struct Notes {
    of: BTreeMap<(Severity, String, &'static str), Vec<String>>,
    /// Those of which only the number is known.
    counts: BTreeMap<(Severity, String, &'static str), i64>,
    todos: Vec<Todo>,
}

/// Something that the copy leaves to people. Unlike findings it has names, since somebody has
/// to find the thing. Never a secret.
pub struct Todo {
    pub id: String,
    pub team: Option<i64>,
    pub name: String,
    /// Such as the channel.
    pub detail: String,
    /// One sentence for all things of its kind.
    pub todo: &'static str,
}

impl Notes {
    pub fn todo(&mut self, todo: Todo) {
        self.todos.push(todo);
    }

    pub fn add(&mut self, severity: Severity, item: &str, reason: &'static str, id: impl ToString) {
        let key = (severity, item.to_owned(), reason);
        self.of.entry(key).or_default().push(id.to_string());
    }

    pub fn count(&mut self, severity: Severity, item: &str, reason: &'static str, count: i64) {
        let key = (severity, item.to_owned(), reason);
        *self.counts.entry(key).or_default() += count;
    }

    pub fn findings(self, entity: &str) -> Vec<Finding> {
        let known = self.of.into_iter().map(|(key, ids)| (key, Found::of(ids)));
        let counted = self
            .counts
            .into_iter()
            .map(|(key, n)| (key, Found::from(n)));
        let list = known
            .chain(counted)
            .map(|((severity, item, reason), found)| Finding {
                severity,
                entity: entity.to_owned(),
                item,
                reason: reason.to_owned(),
                count: found.count,
                ids: found.ids,
            });
        list.collect()
    }
}

/// Rows of the source, and what became of them.
#[derive(Debug, Default, Clone, Copy)]
pub struct Sums {
    /// Rows that the target did not allow, maybe because of one that is gone at the source.
    pub refused: i64,
    /// Of an earlier run they can still be here, and must not be taken for gone.
    pub unreadable: i64,
    pub read: i64,
    pub written: i64,
    pub skipped: i64,
}

/// One row of the source as rows of the target. None: it is left out on purpose.
pub struct Made {
    pub id: String,
    pub rows: Vec<Row>,
}

pub fn quoted(name: &str) -> String {
    crate::source::ident(name)
}

/// Rows as a parameter, with the numbers that [`parse`] reads.
fn rows_text(rows: Value) -> String {
    app_core::json::write_exact(&rows)
}

fn hash(value: &Value) -> String {
    let digest = Sha256::digest(value.to_string().as_bytes());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// Same key in the table `t` and in the rows `k`.
fn same_key(target: &Target) -> String {
    let parts = target.key.iter().map(|name| match name.strip_prefix('?') {
        Some(name) => format!("t.{0} IS NOT DISTINCT FROM k.{0}", quoted(name)),
        None => format!("t.{0} = k.{0}", quoted(name)),
    });
    parts.collect::<Vec<_>>().join(" AND ")
}

fn key_of(target: &Target, row: &Row) -> String {
    let columns = target.key.iter().map(|name| name.trim_start_matches('?'));
    let key: Row = columns
        .map(|name| (name.to_owned(), row.get(name).cloned().unwrap_or_default()))
        .collect();
    Value::Object(key).to_string()
}

fn parse(text: &str) -> Result<Row, CopyError> {
    match app_core::json::read_exact(text) {
        Some((Value::Object(row), _)) => Ok(row),
        _ => Err(CopyError::Stop(
            "the target sent a row that is no JSON".into(),
        )),
    }
}

/// Only its content is empty, so nobody has written something there.
fn is_blank(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(Value::Array(list)) => list.is_empty(),
        Some(Value::Object(map)) => map.is_empty(),
        Some(Value::Number(_) | Value::Bool(true)) => false,
    }
}

/// Something at the target does not allow the row: another one with the same name, or a
/// rule of the table.
fn refused(error: &sqlx::Error) -> bool {
    let code = error.as_database_error().and_then(|error| error.code());
    code.is_some_and(|code| code.starts_with("23") || code.starts_with("22"))
}

const TAKEN: &str = "were not copied: the new instance does not allow them, since something else \
                     there has the same unique value, or a value is out of range";
const BAD: &str = "hold a value that the new instance cannot store, such as a number or a time out \
                   of range. They were not copied. Repair them at the source";
const EDITED: &str = "were changed on both sides after the last copy. The change at the new \
                      instance stays, and that of the source was not copied";
const REPLACED: &str = "were changed on both sides. The clients were back at the old instance, so \
                        its change counts. What was here is in the table migration_replaced";
const STRICTER: &str = "have different rights on both sides since the last copy. The lower ones, \
                        which they have here, stay. Look if that is right";
const KEPT: &str = "were changed at the new instance after the last copy. That stays";
const REMOVED: &str = "were deleted at the new instance after the last copy, and stay deleted";
const FOREIGN: &str = "were not copied: the new instance has something else with the same number, \
                       which was made there";
const ORPHAN: &str = "were not copied: what they belong to was not copied";
const TWICE: &str = "are there more than once under the same name. One was copied";

pub struct Writer<'a> {
    pub source: &'a str,
    /// Names this run.
    pub run: &'a str,
    /// The clients were back at the old instance after a cutover: of a setting that was
    /// changed on both sides its value counts.
    pub returned: bool,
}

/// What `migration_copied` knows about a row.
struct Known {
    columns: Row,
    run: String,
}

impl Writer<'_> {
    /// Writes one page.
    pub async fn write(
        &self,
        db: &mut PgConnection,
        target: &Target,
        made: Vec<Made>,
        notes: &mut Notes,
    ) -> Result<Sums, CopyError> {
        for todo in std::mem::take(&mut notes.todos) {
            sqlx::query(
                "INSERT INTO migration_todo (source, entity, id, todo, team_id, name, detail, run) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
                 ON CONFLICT (source, entity, id, todo) DO UPDATE SET team_id = excluded.team_id, \
                 name = excluded.name, detail = excluded.detail, run = excluded.run",
            )
            .bind(self.source)
            .bind(target.entity)
            .bind(todo.id)
            .bind(todo.todo)
            .bind(todo.team)
            // Postgres has no text with NUL.
            .bind(todo.name.replace('\0', ""))
            .bind(todo.detail.replace('\0', ""))
            .bind(self.run)
            .execute(&mut *db)
            .await?;
        }
        self.rows(db, target, made, notes).await
    }

    async fn rows(
        &self,
        db: &mut PgConnection,
        target: &Target,
        made: Vec<Made>,
        notes: &mut Notes,
    ) -> Result<Sums, CopyError> {
        let mut sums = Sums {
            read: made.len() as i64,
            ..Sums::default()
        };
        // Which row of the source each one is from, and which of those got lost.
        let mut from = Vec::new();
        let mut all = Vec::new();
        for (n, one) in made.iter().enumerate() {
            for row in &one.rows {
                from.push(n);
                all.push(Value::Object(row.clone()));
            }
        }
        let mut good: Vec<bool> = made.iter().map(|one| !one.rows.is_empty()).collect();
        let mut rows: Vec<(usize, String, Row)> = Vec::new();
        for (n, text) in normal(db, target, &all).await?.into_iter().enumerate() {
            let Some(text) = text else {
                if good[from[n]] {
                    good[from[n]] = false;
                    sums.unreadable += 1;
                    notes.add(Severity::Blocker, "", BAD, &made[from[n]].id);
                }
                continue;
            };
            // Only the columns that we write.
            let wanted = all[n].as_object();
            let mut row = parse(&text)?;
            row.retain(|name, _| wanted.is_some_and(|wanted| wanted.contains_key(name)));
            rows.push((from[n], String::new(), row));
        }
        self.check_refs(db, target, &mut rows, &mut good, &made, notes)
            .await?;
        for (_, key, row) in &mut rows {
            *key = key_of(target, row);
        }
        if !target.track {
            let mut seen = HashSet::new();
            rows.retain(|(_, key, _)| seen.insert(key.clone()));
            // What is there already is as good.
            insert(db, target, &rows).await?;
            sums.written = good.iter().filter(|good| **good).count() as i64;
            sums.skipped = sums.read - sums.written;
            return Ok(sums);
        }
        let keys: Vec<String> = rows.iter().map(|(_, key, _)| key.clone()).collect();
        let known = self.known(db, target, &keys).await?;
        let mut seen: HashSet<String> = HashSet::new();
        rows.retain(|(n, key, _)| {
            let again = known.get(key).is_some_and(|known| known.run == self.run);
            if again || !seen.insert(key.clone()) {
                notes.add(Severity::Info, "", TWICE, &made[*n].id);
                good[*n] = false;
                return false;
            }
            true
        });
        let current = current(db, target, rows.iter().map(|(.., row)| row)).await?;

        let mut fresh = Vec::new();
        let mut copied = Vec::new();
        for (n, key, row) in rows {
            let id = &made[n].id;
            match (known.get(&key), current.get(&key)) {
                (None, None) => fresh.push((n, key, row)),
                (Some(known), None) => {
                    notes.add(Severity::Info, "", REMOVED, id);
                    copied.push((key, known.columns.clone()));
                }
                (None, Some(_)) if !target.adopt => {
                    notes.add(Severity::Blocker, "", FOREIGN, id);
                    good[n] = false;
                }
                (None, Some(old))
                    if target
                        .same
                        .iter()
                        .any(|name| old.get(*name) != row.get(*name)) =>
                {
                    notes.add(Severity::Blocker, "", FOREIGN, id);
                    good[n] = false;
                }
                (known, Some(old)) => {
                    let merged = merge(known, old, &row, target.quiet, self.returned);
                    if merged.is_stricter {
                        notes.add(Severity::Warning, "", STRICTER, id);
                    }
                    match merged.edited {
                        Edited::No => {}
                        Edited::Here => notes.add(Severity::Info, "", KEPT, id),
                        Edited::Both => notes.add(Severity::Warning, "", EDITED, id),
                    }
                    let change = &merged.change;
                    if change.is_empty() || update(db, target, &row, change).await? {
                        if !merged.replaced.is_empty() {
                            let name = name_of(target, old);
                            notes.add(Severity::Warning, &name, REPLACED, id);
                            keep(db, target, &key, &name, old, &merged.replaced).await?;
                        }
                        copied.push((key, merged.hashes));
                    } else {
                        notes.add(Severity::Blocker, "", TAKEN, id);
                        sums.refused += 1;
                        good[n] = false;
                        // Still there at the source, so it is not removed here.
                        if let Some(known) = known {
                            copied.push((key, known.columns.clone()));
                        }
                    }
                }
            }
        }
        let inserted = insert(db, target, &fresh).await?;
        for (n, key, row) in fresh {
            if inserted.contains(&key) {
                let hashes = row
                    .iter()
                    .map(|(name, value)| (name.clone(), json!(hash(value))));
                copied.push((key, hashes.collect()));
            } else {
                notes.add(Severity::Blocker, "", TAKEN, &made[n].id);
                sums.refused += 1;
                good[n] = false;
            }
        }
        self.remember(db, target, copied).await?;
        sums.written = good.iter().filter(|good| **good).count() as i64;
        sums.skipped = sums.read - sums.written;
        Ok(sums)
    }

    async fn check_refs(
        &self,
        db: &mut PgConnection,
        target: &Target,
        rows: &mut Vec<(usize, String, Row)>,
        good: &mut [bool],
        made: &[Made],
        notes: &mut Notes,
    ) -> Result<(), CopyError> {
        for link in target.refs {
            let text = |row: &Row| match row.get(link.column) {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                Some(other) => Some(other.to_string()),
            };
            let wanted: BTreeSet<String> = rows.iter().filter_map(|(.., row)| text(row)).collect();
            let (column, kind) = link.to;
            let sql = format!(
                "SELECT {0}::text FROM {1} WHERE {0} = ANY($1::text[]::{kind}[])",
                quoted(column),
                quoted(link.table)
            );
            let there: HashSet<String> = sqlx::query_scalar(AssertSqlSafe(sql))
                .bind(wanted.into_iter().collect::<Vec<_>>())
                .fetch_all(&mut *db)
                .await?
                .into_iter()
                .collect();
            rows.retain_mut(|(n, _, row)| {
                let value = text(row);
                if value.as_ref().is_some_and(|value| there.contains(value)) {
                    return true;
                }
                if link.need == Need::Always || link.need == Need::IfGiven && value.is_some() {
                    notes.add(Severity::Info, link.column, ORPHAN, &made[*n].id);
                    good[*n] = false;
                    return false;
                }
                row.insert(link.column.to_owned(), Value::Null);
                true
            });
        }
        Ok(())
    }

    async fn known(
        &self,
        db: &mut PgConnection,
        target: &Target,
        keys: &[String],
    ) -> Result<BTreeMap<String, Known>, CopyError> {
        let rows: Vec<(String, Value, String)> = sqlx::query_as(
            "SELECT key, columns, run FROM migration_copied \
             WHERE source = $1 AND entity = $2 AND key = ANY($3)",
        )
        .bind(self.source)
        .bind(target.entity)
        .bind(keys)
        .fetch_all(&mut *db)
        .await?;
        let rows = rows.into_iter().map(|(key, columns, run)| {
            let columns = columns.as_object().cloned().unwrap_or_default();
            (key, Known { columns, run })
        });
        Ok(rows.collect())
    }

    async fn remember(
        &self,
        db: &mut PgConnection,
        target: &Target,
        copied: Vec<(String, Row)>,
    ) -> Result<(), CopyError> {
        let (keys, columns): (Vec<String>, Vec<Value>) = copied
            .into_iter()
            .map(|(key, columns)| (key, Value::Object(columns)))
            .unzip();
        sqlx::query(
            "INSERT INTO migration_copied (source, entity, key, columns, run) \
             SELECT $1, $2, key, columns, $5 FROM unnest($3::text[], $4::jsonb[]) n (key, columns) \
             ON CONFLICT (source, entity, key) \
             DO UPDATE SET columns = excluded.columns, run = excluded.run",
        )
        .bind(self.source)
        .bind(target.entity)
        .bind(keys)
        .bind(columns)
        .bind(self.run)
        .execute(&mut *db)
        .await?;
        Ok(())
    }

    /// Rows that an earlier run has copied and this one has not seen: they are gone at the
    /// source. Up to 1,000 of them. Returns how many are left, or 0.
    pub async fn sweep(
        &self,
        db: &mut PgConnection,
        target: &Target,
        notes: &mut Notes,
    ) -> Result<usize, CopyError> {
        let gone: Vec<(String, Value)> = sqlx::query_as(
            "SELECT key, columns FROM migration_copied \
             WHERE source = $1 AND entity = $2 AND run <> $3 ORDER BY key LIMIT 1000",
        )
        .bind(self.source)
        .bind(target.entity)
        .bind(self.run)
        .fetch_all(&mut *db)
        .await?;
        let keys = gone.iter().map(|(key, _)| parse(key));
        let keys: Vec<Row> = keys.collect::<Result<_, _>>()?;
        let current = current(db, target, keys.iter()).await?;
        for ((key, columns), row) in gone.iter().zip(&keys) {
            let Some(now) = current.get(key) else {
                continue;
            };
            let empty = Row::new();
            let hashes = columns.as_object().unwrap_or(&empty);
            let is_same = |(name, old): (&String, &Value)| {
                now.get(name)
                    .is_some_and(|value| old == &json!(hash(value)))
            };
            if target.gone == Gone::Ignore {
                continue;
            }
            if target.gone == Gone::Tell {
                let reason = "are gone at the source since the last copy. They stay here, since \
                              much depends on them. Remove them by hand if you want";
                notes.add(Severity::Warning, "", reason, key);
            } else if hashes.iter().all(is_same) {
                let sql = format!(
                    "DELETE FROM {0} t USING jsonb_populate_record(null::{0}, $1) k WHERE {1}",
                    quoted(target.table),
                    same_key(target)
                );
                sqlx::query(AssertSqlSafe(sql))
                    .bind(Value::Object(row.clone()))
                    .execute(&mut *db)
                    .await?;
                let reason = "were deleted, since they are gone at the source";
                notes.add(Severity::Info, "", reason, key);
            } else {
                let reason = "are gone at the source since the last copy. They were changed here, \
                              so they stay";
                notes.add(Severity::Warning, "", reason, key);
            }
        }
        let keys: Vec<&String> = gone.iter().map(|(key, _)| key).collect();
        sqlx::query(
            "DELETE FROM migration_copied WHERE source = $1 AND entity = $2 AND key = ANY($3)",
        )
        .bind(self.source)
        .bind(target.entity)
        .bind(keys)
        .execute(&mut *db)
        .await?;
        Ok(gone.len())
    }
}

/// The rows as the target would show them: the same numbers, times and order of keys. None:
/// it cannot store a value of this one. Writes nothing.
async fn normal(
    db: &mut PgConnection,
    target: &Target,
    rows: &[Value],
) -> Result<Vec<Option<String>>, CopyError> {
    if let Some(all) = normal_all(db, target, rows).await? {
        return Ok(all.into_iter().map(Some).collect());
    }
    // Each on its own, to keep the others.
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let found = normal_all(db, target, std::slice::from_ref(row)).await?;
        out.push(found.and_then(|mut found| found.pop()));
    }
    Ok(out)
}

/// None: one of them has a bad value.
async fn normal_all(
    db: &mut PgConnection,
    target: &Target,
    rows: &[Value],
) -> Result<Option<Vec<String>>, CopyError> {
    let sql = format!(
        "SELECT to_jsonb(r)::text FROM jsonb_array_elements($1::jsonb) WITH ORDINALITY e (v, n), \
         LATERAL jsonb_populate_record(null::{}, e.v) r ORDER BY e.n",
        quoted(target.table)
    );
    let mut inner = db.begin().await?;
    let found = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(rows_text(Value::Array(rows.to_vec())))
        .fetch_all(&mut *inner)
        .await;
    match found {
        Ok(found) => {
            inner.commit().await?;
            Ok(Some(found))
        }
        Err(error) if refused(&error) => {
            inner.rollback().await?;
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// The rows with these keys as they are at the target, locked.
async fn current(
    db: &mut PgConnection,
    target: &Target,
    rows: impl Iterator<Item = &Row>,
) -> Result<BTreeMap<String, Row>, CopyError> {
    let sql = format!(
        "SELECT to_jsonb(t)::text FROM {0} t JOIN jsonb_populate_recordset(null::{0}, $1::jsonb) k \
         ON {1} FOR UPDATE OF t",
        quoted(target.table),
        same_key(target)
    );
    let found: Vec<String> = sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(rows_text(Value::Array(
            rows.cloned().map(Value::Object).collect(),
        )))
        .fetch_all(&mut *db)
        .await?;
    let mut out = BTreeMap::new();
    for text in found {
        let row = parse(&text)?;
        out.insert(key_of(target, &row), row);
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edited {
    No,
    Here,
    Both,
}

/// What people know the row by, if that is neither an address nor a secret.
fn name_of(target: &Target, row: &Row) -> String {
    if target.entity == "users" {
        return String::new();
    }
    let names = ["key", "name", "label", "title"];
    let mut names = names.iter().filter_map(|name| row.get(*name)?.as_str());
    names.find(|name| !name.is_empty()).unwrap_or("").to_owned()
}

/// Saves what was here before the old instance's value is written over it.
async fn keep(
    db: &mut PgConnection,
    target: &Target,
    key: &str,
    name: &str,
    row: &Row,
    columns: &[String],
) -> Result<(), CopyError> {
    let is_secret = |column: &str| {
        let parts = [
            "password",
            "hash",
            "secret",
            "sealed",
            "token",
            "credential",
        ];
        parts.iter().any(|part| column.contains(part))
    };
    let values = columns.iter().map(|column| match row.get(column) {
        Some(value) if !is_secret(column) => value.clone(),
        _ => Value::Null,
    });
    sqlx::query(
        "INSERT INTO migration_replaced (entity, key, name, column_name, value) \
         SELECT $1, $2, $3, * FROM unnest($4::text[], $5::jsonb[])",
    )
    .bind(target.entity)
    .bind(key)
    .bind(name)
    .bind(columns)
    .bind(values.collect::<Vec<_>>())
    .execute(&mut *db)
    .await?;
    Ok(())
}

/// Rights that differ on both sides: true if those here are the lower ones.
fn is_stricter(column: &str, here: &Value, there: &Value) -> bool {
    match column {
        "level" => here.as_i64() < there.as_i64(),
        "is_active"
        | "is_admin"
        | "is_instance_admin"
        | "members_can_create_projects"
        | "members_can_invite"
        | "members_can_use_personal_api_keys"
        | "members_can_see_org_members"
        | "allow_publicly_shared_resources" => here == false && there == true,
        "is_private" | "enforce_2fa" | "needs_password" => here == true && there == false,
        "scopes" => is_part(here, there, |scope, all| {
            // To write includes to read.
            let write = scope.as_str().and_then(|scope| scope.strip_suffix(":read"));
            let write = write.map(|object| json!(format!("{object}:write")));
            all.contains(&json!("*")) || write.is_some_and(|write| all.contains(&write))
        }),
        // Null is no limit.
        "allowed_domains" | "scoped_teams" | "scoped_organizations" => {
            here.is_array() && there.is_null() || is_part(here, there, |_, _| false)
        }
        // Null is never.
        "expires_at" => {
            let time = |value: &Value| DateTime::parse_from_rfc3339(value.as_str()?).ok();
            time(here).is_some_and(|here| {
                there.is_null() || time(there).is_some_and(|there| here < there)
            })
        }
        _ => false,
    }
}

/// Whether all of the list here is in the one there, or else covered by it.
fn is_part(here: &Value, there: &Value, covers: impl Fn(&Value, &[Value]) -> bool) -> bool {
    let (Some(here), Some(there)) = (here.as_array(), there.as_array()) else {
        return false;
    };
    { here.iter() }.all(|one| there.contains(one) || covers(one, there))
}

struct Merged {
    /// Columns to write.
    change: Row,
    /// The hashes from then on.
    hashes: Row,
    /// Whether something stays that differs from the source.
    edited: Edited,
    /// Columns where a value from here gives way.
    replaced: Vec<String>,
    /// Rights were changed on both sides, and those here stay.
    is_stricter: bool,
}

fn merge(known: Option<&Known>, old: &Row, new: &Row, quiet: &[&str], returned: bool) -> Merged {
    let (mut change, mut hashes, mut edited) = (Row::new(), Row::new(), Edited::No);
    let (mut replaced, mut stricter) = (Vec::new(), false);
    for (name, value) in new {
        let now = old.get(name).unwrap_or(&Value::Null);
        let written = known.map(|known| known.columns.get(name));
        let is_ours = match written {
            // Not copied before: only what is missing.
            None => is_blank(Some(now)),
            // A column that an older version of this program did not copy.
            Some(None) => is_blank(Some(now)),
            Some(Some(written)) => *written == json!(hash(now)),
        };
        if now == value {
            hashes.insert(name.clone(), json!(hash(value)));
        } else if is_ours {
            change.insert(name.clone(), value.clone());
            hashes.insert(name.clone(), json!(hash(value)));
        } else {
            // A row that was made here has its own values, and nobody has to know.
            let written = written.flatten().cloned().unwrap_or(json!(""));
            let same_there = written == json!(hash(value));
            // A password that was changed there is the one that its user knows.
            let counts = !quiet.contains(&name.as_str()) || name == "password_hash";
            if returned && known.is_some() && counts && !same_there {
                if is_stricter(name, now, value) {
                    stricter = true;
                } else {
                    change.insert(name.clone(), value.clone());
                    hashes.insert(name.clone(), json!(hash(value)));
                    replaced.push(name.clone());
                    continue;
                }
            } else if known.is_some() && !quiet.contains(&name.as_str()) {
                edited = edited.max(if same_there {
                    Edited::Here
                } else {
                    Edited::Both
                });
            }
            hashes.insert(name.clone(), written);
        }
    }
    Merged {
        change,
        hashes,
        edited,
        replaced,
        is_stricter: stricter,
    }
}

/// False if the target does not allow it.
async fn update(
    db: &mut PgConnection,
    target: &Target,
    row: &Row,
    change: &Row,
) -> Result<bool, CopyError> {
    let columns: Vec<String> = change
        .keys()
        .map(|name| format!("{0} = k.{0}", quoted(name)))
        .collect();
    let sql = format!(
        "UPDATE {0} t SET {1} FROM jsonb_populate_record(null::{0}, $1::jsonb) k WHERE {2}",
        quoted(target.table),
        columns.join(", "),
        same_key(target)
    );
    let mut inner = db.begin().await?;
    let done = sqlx::query(AssertSqlSafe(sql))
        .bind(rows_text(Value::Object(row.clone())))
        .execute(&mut *inner)
        .await;
    match done {
        Ok(_) => inner.commit().await?,
        Err(error) if refused(&error) => {
            inner.rollback().await?;
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    }
    Ok(true)
}

/// Returns the keys of the rows that are there now.
async fn insert(
    db: &mut PgConnection,
    target: &Target,
    rows: &[(usize, String, Row)],
) -> Result<HashSet<String>, CopyError> {
    let mut done = HashSet::new();
    if rows.is_empty() {
        return Ok(done);
    }
    let mut inner = db.begin().await?;
    match insert_all(&mut inner, target, rows).await {
        Ok(keys) => {
            inner.commit().await?;
            return Ok(keys);
        }
        Err(CopyError::Database(error)) if refused(&error) => inner.rollback().await?,
        Err(error) => return Err(error),
    }
    // One of them is not allowed. Each on its own, to keep the others.
    for row in rows {
        let mut inner = db.begin().await?;
        match insert_all(&mut inner, target, std::slice::from_ref(row)).await {
            Ok(keys) => {
                inner.commit().await?;
                done.extend(keys);
            }
            Err(CopyError::Database(error)) if refused(&error) => inner.rollback().await?,
            Err(error) => return Err(error),
        }
    }
    Ok(done)
}

async fn insert_all(
    db: &mut PgConnection,
    target: &Target,
    rows: &[(usize, String, Row)],
) -> Result<HashSet<String>, CopyError> {
    let Some((_, _, first)) = rows.first() else {
        return Ok(HashSet::new());
    };
    let columns: Vec<String> = first.keys().map(|name| quoted(name)).collect();
    let columns = columns.join(", ");
    let sql = format!(
        "INSERT INTO {0} AS t ({columns}) SELECT {columns} \
         FROM jsonb_populate_recordset(null::{0}, $1::jsonb) ON CONFLICT DO NOTHING \
         RETURNING to_jsonb(t)::text AS row",
        quoted(target.table)
    );
    let values = rows.iter().map(|(.., row)| Value::Object(row.clone()));
    let made = sqlx::query(AssertSqlSafe(sql))
        .bind(rows_text(Value::Array(values.collect())))
        .fetch_all(&mut *db)
        .await?;
    let mut keys = HashSet::new();
    for row in made {
        keys.insert(key_of(target, &parse(row.try_get("row")?)?));
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(value: Value) -> Row {
        value.as_object().unwrap().clone()
    }

    fn hashed(value: Value) -> Known {
        let value = row(value);
        let columns = value
            .iter()
            .map(|(name, value)| (name.clone(), json!(hash(value))));
        Known {
            columns: columns.collect(),
            run: "1".into(),
        }
    }

    #[test]
    fn what_was_changed_here_stays() {
        let known = hashed(json!({"a": 1, "b": 1, "c": 1}));
        let old = row(json!({"a": 1, "b": 2, "c": 2, "own": 5}));
        let new = row(json!({"a": 3, "b": 3, "c": 2}));
        let merged = merge(Some(&known), &old, &new, &[], false);
        assert_eq!(merged.change, row(json!({"a": 3})));
        assert_eq!(merged.edited, Edited::Both);
        assert!(merged.replaced.is_empty());
        // `b` is still not ours at the next run, `c` is the same on both sides.
        let known = Known {
            columns: merged.hashes,
            run: "2".into(),
        };
        let old = row(json!({"a": 3, "b": 2, "c": 2}));
        let new = row(json!({"a": 4, "b": 4, "c": 4}));
        let merged = merge(Some(&known), &old, &new, &[], false);
        assert_eq!(merged.change, row(json!({"a": 4, "c": 4})));
        assert_eq!(merged.edited, Edited::Both);
    }

    #[test]
    fn after_a_way_back_the_old_instance_counts() {
        let known = hashed(json!({
            "theirs": 1, "ours": 1, "both": 1, "used": 1, "password_hash": "a", "level": 8,
        }));
        let old = row(json!({
            "theirs": 1, "ours": 2, "both": 2, "used": 2, "password_hash": "b", "level": 1,
        }));
        let new = row(json!({
            "theirs": 3, "ours": 1, "both": 3, "used": 3, "password_hash": "c", "level": 15,
        }));
        let quiet = ["used", "password_hash"];
        let merged = merge(Some(&known), &old, &new, &quiet, true);
        let change = json!({"theirs": 3, "both": 3, "password_hash": "c"});
        assert_eq!(merged.change, row(change));
        assert_eq!(merged.replaced, ["both", "password_hash"]);
        assert_eq!(merged.edited, Edited::Here);
        assert!(merged.is_stricter);
        // Higher here than there: the lower ones count again.
        let old = row(json!({"level": 15}));
        let merged = merge(Some(&known), &old, &row(json!({"level": 1})), &[], true);
        assert_eq!(merged.change, row(json!({"level": 1})));
        // The same again changes nothing.
        let known = Known {
            columns: merged.hashes,
            run: "2".into(),
        };
        let now = row(json!({"level": 1}));
        let merged = merge(Some(&known), &now, &now, &[], true);
        assert!(merged.change.is_empty() && merged.replaced.is_empty());
    }

    #[test]
    fn the_narrower_right_of_both_sides_stays() {
        let (early, late) = ("2027-01-01T00:00:00+00:00", "2027-01-01T02:00:00Z");
        for (column, narrow, wide) in [
            ("scopes", json!(["flag:read"]), json!(["*"])),
            ("scopes", json!(["flag:read"]), json!(["flag:write"])),
            ("scopes", json!([]), json!(["flag:read"])),
            ("scopes", json!(["a:read"]), json!(["b:read", "a:read"])),
            ("scoped_teams", json!([1]), json!([1, 2])),
            ("scoped_organizations", json!(["a"]), json!(null)),
            ("allowed_domains", json!([]), json!(["example.com"])),
            ("allowed_domains", json!([]), json!(null)),
            ("expires_at", json!(early), json!(late)),
            ("expires_at", json!(early), json!(null)),
            ("members_can_invite", json!(false), json!(true)),
            ("enforce_2fa", json!(true), json!(false)),
            ("needs_password", json!(true), json!(false)),
        ] {
            let known = hashed(json!({ column: "before" }));
            let of = |value: &Value| row(json!({ column: value }));
            let merged = merge(Some(&known), &of(&narrow), &of(&wide), &[], true);
            assert!(merged.is_stricter, "{column} {narrow}");
            assert!(merged.change.is_empty() && merged.replaced.is_empty());
            let merged = merge(Some(&known), &of(&wide), &of(&narrow), &[], true);
            assert!(!merged.is_stricter, "{column} {wide}");
            assert_eq!(merged.change, of(&narrow));
        }
        // Neither is the lower one, so the old instance counts as for anything else.
        let (here, there) = (json!(["a:read"]), json!(["b:read"]));
        assert!(!is_stricter("scopes", &here, &there));
        assert!(!is_stricter("name", &json!("a"), &json!("b")));
    }

    #[test]
    fn a_row_that_was_made_here_gets_what_it_lacks() {
        let old = row(json!({"name": "x", "text": "", "tags": ["own"]}));
        let new = row(json!({"name": "x", "text": "new", "tags": ["a"]}));
        let merged = merge(None, &old, &new, &[], true);
        assert_eq!(merged.change, row(json!({"text": "new"})));
        assert_eq!(merged.edited, Edited::No);
        assert!(merged.replaced.is_empty());
    }
}
