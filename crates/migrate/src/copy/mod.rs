//! `migrate copy`: everything but events and recordings, page by page.
//!
//! - [`tables`]: which table goes where. [`write`]: writes a page and keeps edits.
//! - [`access`]: private projects. [`persons`]: what goes through the store of persons.
//! - [`gone`]: persons that changed or went away at the source since the last copy.
//! - [`deletions`]: what the source has promised to delete.
//! - [`media`]: files in text cards.
//!
//! Each page is one unit in `migration_units`, saved with its rows, so a run that was
//! interrupted goes on after the last one. A run that ended is started again from the
//! first page: it brings what has changed at the source, and leaves alone what somebody
//! has changed here.

mod access;
mod alerts;
mod batch_exports;
mod deletions;
mod destinations;
mod early_access;
mod env;
mod errors;
mod experiments;
mod gone;
mod legacy_metrics;
mod logs;
mod logs_alerts;
mod media;
pub mod paused;
mod persons;
mod prompts;
mod row;
mod subscriptions;
mod surveys;
mod symbols;
pub mod tables;
pub mod write;

use std::collections::BTreeMap;

use app_core::ids::TeamId;
use app_core::patterns::LeftOut;
use chrono::Utc;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool, Row as _};
use uuid::Uuid;

use self::access::Project;
pub use self::destinations::{OUR_TEMPLATES, template_name};
use self::env::Env;
use self::row::plain;
pub use self::row::{Old, Sent};
use self::tables::{ACCOUNTS, Cx, NUMBERED, PROJECT_MEMBERS, Side, Spec, THINGS};
use self::write::{Made, Notes, Sums, Target, Writer};
use crate::check::{self, CheckError, Ctx, HUGE_COHORT, HUGE_FLAG, named_with_flags};
use crate::cli::Say;
use crate::config::Config;
use crate::progress::{
    Progress as _, ProgressError, Severity, TargetProgress, Unit, UnitId, describe,
};
use crate::report::{Report, Section};
use crate::source::paging::{Cursor, Keyset, Page};
use crate::source::{Source, SourceError, ident};

/// Step name in `migration_findings`.
pub const STEP: &str = "copy";
/// The unit that stands for the whole run.
pub const RUN: &str = "run";
/// The unit of an entity that says that all pages are there.
const END: &str = "end";
/// In front of the names of entities in `migration_units`.
pub const PREFIX: &str = "copy ";
/// Our numbers start so far above those of the source, which goes on making some until
/// the cutover.
const GAP: i64 = 1_000_000;

#[derive(Debug, thiserror::Error)]
pub enum CopyError {
    #[error(transparent)]
    Source(#[from] SourceError),
    #[error(transparent)]
    Progress(#[from] ProgressError),
    #[error(transparent)]
    Check(#[from] CheckError),
    #[error("the target database failed: {}", describe(.0))]
    Database(sqlx::Error),
    #[error("{0}")]
    Stop(String),
}

impl From<sqlx::Error> for CopyError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl CopyError {
    pub fn is_cancelled(&self) -> bool {
        matches!(
            self,
            Self::Source(SourceError::Cancelled)
                | Self::Check(CheckError::Source(SourceError::Cancelled))
        )
    }
}

/// All entities that a copy writes, in their order.
pub fn entities() -> Vec<String> {
    let of = |list: &'static [Spec]| list.iter().map(|spec| spec.target.entity);
    let all = of(ACCOUNTS)
        .chain([PROJECT_MEMBERS.entity])
        .chain(of(THINGS))
        .chain([persons::GROUPS, deletions::ENTITY, persons::PERSONS])
        .chain(tables::product().map(|spec| spec.target.entity))
        .chain([persons::MEMBERS, persons::OVERRIDES, tables::MEDIA.entity])
        .chain([symbols::SYMBOLS.entity]);
    all.map(|name| format!("{PREFIX}{name}")).collect()
}

/// Entities with the table at the target and the one at the source that they are read from.
pub fn sources(ctx: &Ctx<'_>) -> Vec<(String, &'static str, String)> {
    let specs = ACCOUNTS.iter().chain(THINGS).chain(tables::product());
    let specs = specs.map(|spec| {
        let old = if spec.source == "posthog_project" && !ctx.has_table(spec.source) {
            "posthog_team"
        } else {
            spec.source
        };
        (spec.target.entity, spec.target.table, old)
    });
    let others = [
        (
            persons::PERSONS,
            "persons",
            ctx.schema.person_table.as_str(),
        ),
        (persons::GROUPS, "groups", "posthog_group"),
        (
            persons::OVERRIDES,
            "flag_hash_key_overrides",
            "posthog_featureflaghashkeyoverride",
        ),
        (tables::MEDIA.entity, tables::MEDIA.table, media::TABLE),
        (
            symbols::SYMBOLS.entity,
            symbols::SYMBOLS.table,
            symbols::TABLE,
        ),
    ];
    specs
        .chain(others)
        .filter(|(.., old)| ctx.has_table(old))
        .map(|(entity, table, old)| (format!("{PREFIX}{entity}"), table, old.to_owned()))
        .collect()
}

/// The table of an entity of which every row is known.
pub fn written(entity: &str) -> Option<&'static Target> {
    let specs = ACCOUNTS.iter().chain(THINGS).chain(tables::product());
    let others = [&PROJECT_MEMBERS, &tables::MEDIA, &symbols::SYMBOLS];
    let mut targets = specs.map(|spec| &spec.target).chain(others);
    targets.find(|target| target.entity == entity && target.track)
}

pub async fn is_done(target: &TargetProgress) -> Result<bool, ProgressError> {
    let unit = target.unit(&UnitId::new(STEP, RUN)).await?;
    Ok(unit.is_some_and(|unit| unit.completed_at.is_some()))
}

/// Where the copy of an entity is.
pub struct At {
    entity: &'static str,
    page: u64,
    after: Option<Cursor>,
}

impl At {
    pub fn after(&self) -> Option<&Cursor> {
        self.after.as_ref()
    }
}

/// What the person at the terminal has allowed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    /// Delete persons that are gone at the source, even if that is a large part of all.
    pub many_deletes: bool,
}

pub struct Copy<'a> {
    pub ctx: &'a Ctx<'a>,
    options: Options,
    env: Env,
    target: &'a TargetProgress,
    run: String,
    /// The clients were back at the old instance after a cutover.
    returned: bool,
    say: &'a Say,
}

/// Copies the app data, or the rest of it after an interruption.
pub async fn run(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    options: Options,
    say: &Say,
) -> Result<Report, CopyError> {
    checked(target).await?;
    let ctx = Ctx::new(config, source, target, say).await?;
    let ours = config.target.as_ref();
    let ours = ours.ok_or_else(|| CopyError::Stop("there is no target".into()))?;
    let secret = ours.secret_key.0.clone();
    let env = Env::read(&ctx, target, &secret).await?;
    let id = UnitId::new(STEP, RUN);
    let old = target.unit(&id).await?;
    let old = old.filter(|unit| unit.completed_at.is_none());
    let old = old.and_then(|unit| {
        let cursor = unit.cursor?;
        let started = cursor["started_at"].as_str()?.parse().ok()?;
        Some((cursor["run"].as_str()?.to_owned(), started))
    });
    let (run, started) = if let Some((run, started)) = old {
        say("going on with the copy that was interrupted");
        (run, started)
    } else {
        make_room(&ctx, target).await?;
        let entities = entities();
        let names: Vec<&str> = entities.iter().map(String::as_str).collect();
        target.forget(&names).await?;
        let (run, started) = (Uuid::now_v7().to_string(), Utc::now());
        let cursor = json!({"run": run, "started_at": started});
        let unit = Unit {
            cursor: Some(cursor),
            ..Unit::default()
        };
        // From now on persons of the old instance can turn up in events.
        app_core::migration::open(target.pool()).await?;
        target.save(&id, &unit, STEP, &[]).await?;
        (run, started)
    };
    let copy = Copy {
        ctx: &ctx,
        options,
        env,
        target,
        run,
        returned: app_core::migration::returned_at(target.pool())
            .await?
            .is_some(),
        say,
    };
    copy.everything().await?;
    let cursor = json!({"run": copy.run, "started_at": started});
    let unit = Unit {
        cursor: Some(cursor),
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    target.save(&id, &unit, STEP, &[]).await?;
    target.finish(STEP).await?;
    let mut findings = target.findings().await?;
    findings.retain(|finding| finding.step == STEP);
    let sections = vec![copy.summary().await?];
    let mut report = Report::new(STEP, &config.source_name, started, sections, findings);
    report.paused_seconds = source.gate.paused().as_secs();
    Ok(report)
}

/// Only what `check` has found counts: this step may well solve what it has found itself.
async fn checked(target: &TargetProgress) -> Result<(), CopyError> {
    let id = UnitId::new(check::CHECKS, check::RUN);
    let unit = target.unit(&id).await?;
    if unit.is_none_or(|unit| unit.completed_at.is_none()) {
        return Err(CopyError::Stop(
            "`migrate check` has not run to its end. Run it first".into(),
        ));
    }
    let findings = target.findings().await?;
    let open: Vec<String> = findings
        .iter()
        .filter(|found| {
            found.step == check::STEP
                && found.finding.severity == Severity::Blocker
                && found.accepted_at.is_none()
        })
        .map(|found| format!("#{}", found.id))
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    Err(CopyError::Stop(format!(
        "`migrate check` found what stops the migration: {}. Solve it and check again, or accept \
         it with `migrate accept`. `migrate findings` lists them",
        open.join(" ")
    )))
}

/// The numbers of the source must be free here, and stay free.
async fn make_room(ctx: &Ctx<'_>, target: &TargetProgress) -> Result<(), CopyError> {
    for (table, sources) in NUMBERED {
        let mut highest = 0;
        for name in *sources {
            if ctx.has_table(name) {
                let sql = format!("SELECT coalesce(max(id), 0)::bigint FROM {}", ident(name));
                highest = highest.max(ctx.pg(name, sql).scalar::<i64>().await?);
            }
        }
        let quoted = ident(table);
        let sql = format!(
            "SELECT count(*) FROM {quoted} t WHERE id <= $2 AND NOT EXISTS \
             (SELECT 1 FROM migration_copied c WHERE c.source = $1 AND c.entity = $3 \
              AND c.key = '{{\"id\":' || t.id || '}}')"
        );
        let others: i64 = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(target.source())
            .bind(highest)
            .bind(table)
            .fetch_one(target.pool())
            .await?;
        if others > 0 && matches!(*table, "users" | "projects" | "teams") {
            return Err(CopyError::Stop(format!(
                "the new instance has {others} {table} of its own with numbers that the source \
                 uses too. Copy into an empty instance, before anybody signs up there"
            )));
        }
        let sequence: String = sqlx::query_scalar("SELECT pg_get_serial_sequence($1, 'id')")
            .bind(table)
            .fetch_one(target.pool())
            .await?;
        let sql = format!("SELECT setval($1::regclass, greatest(last_value, $2)) FROM {sequence}");
        sqlx::query(AssertSqlSafe(sql))
            .bind(&sequence)
            .bind(highest + GAP)
            .execute(target.pool())
            .await?;
    }
    Ok(())
}

impl Copy<'_> {
    pub fn pool(&self) -> &PgPool {
        self.target.pool()
    }

    async fn everything(&self) -> Result<(), CopyError> {
        for spec in ACCOUNTS {
            self.table(spec).await?;
        }
        self.project_members().await?;
        for spec in THINGS {
            self.table(spec).await?;
        }
        (self.say)("groups and persons");
        persons::groups(self).await?;
        // First, so that somebody who was deleted and came back is copied as a new person.
        deletions::copy(self).await?;
        persons::persons(self).await?;
        for spec in tables::product() {
            self.table(spec).await?;
        }
        self.rules_left_out().await?;
        persons::static_members(self).await?;
        persons::overrides(self).await?;
        media::copy(self).await?;
        symbols::copy(self).await
    }

    /// Names the rules for exceptions and logs that do nothing here.
    async fn rules_left_out(&self) -> Result<(), CopyError> {
        let mut notes = Notes::default();
        let over = "need too much memory together with the other rules of their project. They do \
                    nothing until somebody shortens or deletes some";
        for &team in self.env.teams.keys() {
            // The filters that cannot be read are named with their row.
            for (id, why) in app_errors::rules_left_out(self.pool(), TeamId(team)).await? {
                if why == LeftOut::NoMemory {
                    notes.add(Severity::Warning, "error tracking", over, id);
                }
            }
            for (id, why) in app_logs::rules_left_out(self.pool(), TeamId(team)).await? {
                let reason = match why {
                    LeftOut::NoMemory => over,
                    LeftOut::After => {
                        "come after a rule that does nothing here. They do nothing either until \
                         somebody corrects that one, so that no log is dropped that it kept"
                    }
                    LeftOut::Unreadable => {
                        "are too large, or have a filter that the new instance cannot read. They \
                         do nothing until somebody corrects them"
                    }
                };
                notes.add(Severity::Warning, "logs", reason, id);
            }
        }
        // Part of an entity, so that the next run forgets it.
        let id = UnitId::new(format!("{PREFIX}logs_sampling_rules"), "limits");
        let findings = notes.findings("rules");
        self.target.save(&id, &done(), STEP, &findings).await?;
        Ok(())
    }

    /// Whole rows of a table in the order of its primary key. None: there is no such table.
    pub fn keyset(&self, table: &str, size: usize) -> Option<Keyset> {
        let shape = self.ctx.schema.postgres(table)?;
        let key = shape.primary_key.iter().map(|name| {
            let kind = shape.columns.get(name).map(|column| column.kind.as_str());
            (name.as_str(), kind.unwrap_or("text"))
        });
        let key: Vec<(&str, &str)> = key.collect();
        Some(Keyset::whole(table, &key, size))
    }

    /// Key and JSON of the rows of a page.
    pub fn texts(page: &Page) -> Result<Vec<(String, String)>, CopyError> {
        let rows = page.rows.iter().map(|row| {
            let text = row.try_get::<String, _>("__row");
            let id = row.try_get::<String, _>("__key0");
            Ok((id?, text?))
        });
        let rows: Result<_, sqlx::Error> = rows.collect();
        rows.map_err(|_| CopyError::Stop("the source sent a row in an unknown form".into()))
    }

    /// Where to go on. None: the entity is done.
    pub async fn start(&self, entity: &'static str) -> Result<Option<At>, CopyError> {
        let units = self.target.units(&format!("{PREFIX}{entity}")).await?;
        if units.contains_key(END) {
            return Ok(None);
        }
        let mut at = At {
            entity,
            page: 0,
            after: None,
        };
        if let Some((name, unit)) = units.iter().next_back() {
            at.page = name.parse().unwrap_or(0);
            let next = unit.cursor.as_ref().map(|cursor| cursor["next"].clone());
            at.after = next.and_then(|next| serde_json::from_value(next).ok());
        }
        Ok(Some(at))
    }

    /// Whether the last page that was saved was the last one of all.
    fn all_pages(&self, at: &At) -> bool {
        at.page > 0 && at.after.is_none()
    }

    fn unit(at: &mut At, next: Option<Cursor>, sums: Sums) -> (UnitId, Unit) {
        at.page += 1;
        let unit = Unit {
            cursor: Some(json!({
                "next": next, "refused": sums.refused, "unreadable": sums.unreadable
            })),
            read: sums.read,
            written: sums.written,
            skipped: sums.skipped,
            checksum: None,
            completed_at: Some(Utc::now()),
        };
        at.after = next;
        let id = UnitId::new(format!("{PREFIX}{}", at.entity), format!("{:010}", at.page));
        (id, unit)
    }

    /// Saves a page. False: it was the last one.
    pub async fn save(
        &self,
        at: &mut At,
        next: Option<Cursor>,
        sums: Sums,
        notes: Notes,
    ) -> Result<bool, CopyError> {
        let (id, unit) = Self::unit(at, next, sums);
        let findings = notes.findings(at.entity);
        self.target.save(&id, &unit, STEP, &findings).await?;
        Ok(at.after.is_some())
    }

    pub async fn end(&self, entity: &str) -> Result<(), CopyError> {
        self.end_with(entity, Notes::default()).await
    }

    async fn end_with(&self, entity: &str, notes: Notes) -> Result<(), CopyError> {
        let unit = Unit {
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        let id = UnitId::new(format!("{PREFIX}{entity}"), END);
        let findings = notes.findings(entity);
        self.target.save(&id, &unit, STEP, &findings).await?;
        Ok(())
    }

    /// Rows of the other tables that belong to these rows.
    async fn sides(
        &self,
        list: &[Side],
        rows: &[Old],
        notes: &mut Notes,
    ) -> Result<(Vec<BTreeMap<String, Vec<Old>>>, i64), CopyError> {
        let mut out = Vec::new();
        let mut unreadable = 0;
        for side in list {
            let mut found: BTreeMap<String, Vec<Old>> = BTreeMap::new();
            let shape = self.ctx.schema.postgres(side.table);
            let kind = shape.and_then(|table| table.columns.get(side.column));
            let mut values: Vec<String> = rows
                .iter()
                .map(|row| row.get(side.from))
                .filter(|value| !value.is_null())
                .map(plain)
                .collect();
            values.sort();
            values.dedup();
            if kind.is_some_and(|kind| kind.kind.contains("int")) {
                values.retain(|value| value.parse::<i32>().is_ok());
            }
            if let Some(kind) = kind.filter(|_| !values.is_empty()) {
                let sql = format!(
                    "SELECT {}::text, to_jsonb(t)::text FROM {} t WHERE {} = ANY($1::text[]::{}[])",
                    ident(side.column),
                    ident(side.table),
                    ident(side.column),
                    kind.kind
                );
                let connection = self.ctx.schema.connection(self.ctx.source, side.table);
                let texts: Vec<(String, String)> = connection.query(sql).bind(values).all().await?;
                for (id, text) in texts {
                    let Some((row, _)) = Old::read(&text) else {
                        unreadable += 1;
                        let reason = "have a part in this table with JSON of more than 128 \
                                      levels, which this program cannot read. That part is \
                                      missing here: make it simpler at the source and copy again, \
                                      or accept it";
                        notes.add(Severity::Blocker, side.table, reason, id);
                        continue;
                    };
                    found.entry(row.id(side.column)).or_default().push(row);
                }
            }
            out.push(found);
        }
        Ok((out, unreadable))
    }

    /// Copies one table.
    async fn table(&self, spec: &'static Spec) -> Result<(), CopyError> {
        let entity = spec.target.entity;
        let mut source = spec.source;
        if source == "posthog_project" && !self.ctx.has_table(source) {
            source = "posthog_team";
        }
        let Some(pages) = self.keyset(source, 500) else {
            return self.end(entity).await;
        };
        let name = UnitId::new(format!("{PREFIX}{entity}"), "0");
        // A number or a name can be in use by a row that is gone at the source, which is
        // only known at the end. Then once more.
        loop {
            let Some(mut at) = self.start(entity).await? else {
                return Ok(());
            };
            if at.page == 0 {
                (self.say)(entity);
            }
            let again = self.target.unit(&name).await?.is_some();
            let run = if again {
                format!("{}+", self.run)
            } else {
                self.run.clone()
            };
            let writer = Writer {
                source: self.target.source(),
                run: &run,
                returned: self.returned,
            };
            while !self.all_pages(&at) {
                self.page(spec, &pages, source, &writer, &mut at).await?;
            }
            let gone = self.sweep(&writer, &spec.target).await?;
            let units = self.target.units(&name.entity).await?;
            let refused = |unit: &Unit| {
                unit.cursor
                    .as_ref()
                    .and_then(|cursor| cursor["refused"].as_i64())
                    > Some(0)
            };
            if again || gone.is_none_or(|gone| gone == 0) || !units.values().any(refused) {
                if gone.is_none() {
                    let mut notes = Notes::default();
                    let reason = "nothing was removed that is gone at the source, since some rows \
                                  there could not be read";
                    notes.count(Severity::Warning, "", reason, 1);
                    return self.end_with(entity, notes).await;
                }
                return self.end(entity).await;
            }
            self.target.forget(&[&name.entity]).await?;
            self.target.save(&name, &done(), STEP, &[]).await?;
        }
    }

    async fn page(
        &self,
        spec: &'static Spec,
        pages: &Keyset,
        source: &str,
        writer: &Writer<'_>,
        at: &mut At,
    ) -> Result<(), CopyError> {
        let connection = self.ctx.schema.connection(self.ctx.source, source);
        let page = pages.page(connection, at.after()).await?;
        let mut notes = Notes::default();
        let mut rows = Vec::new();
        let mut unreadable = 0;
        // Such a number makes them fail there, and must do the same here.
        let is_exact = ["cohorts", "feature_flags"].contains(&spec.target.entity);
        let read = match is_exact {
            true => Old::read_exact,
            false => Old::read,
        };
        let mut huge_cohorts = Vec::new();
        for (id, text) in Self::texts(&page)? {
            match read(&text) {
                Some((row, huge)) => {
                    if huge && spec.target.entity == "cohorts" {
                        huge_cohorts.push(id);
                    } else if huge && is_exact {
                        notes.add(Severity::Warning, "", HUGE_FLAG, id);
                    } else if huge {
                        let reason = "hold a number above 1e308, which is text at the new instance";
                        notes.add(Severity::Warning, "", reason, id);
                    }
                    rows.push(row);
                }
                None => {
                    unreadable += 1;
                    let reason = "have JSON with more than 128 levels, which this program cannot \
                                  read. They were not copied";
                    notes.add(Severity::Blocker, "", reason, id);
                }
            }
        }
        for (id, item) in named_with_flags(self.ctx, &huge_cohorts).await? {
            notes.add(Severity::Warning, &item, HUGE_COHORT, id);
        }
        let (sides, parts) = self.sides(spec.sides, &rows, &mut notes).await?;
        let mut cx = Cx {
            env: &self.env,
            sides: &sides,
            list: spec.sides,
            notes: &mut notes,
        };
        let made = rows.iter().map(|old| Made {
            id: old.id("id"),
            rows: (spec.make)(&mut cx, old),
        });
        let made: Vec<Made> = made.collect();
        let mut transaction = self.pool().begin().await?;
        let mut sums = writer
            .write(&mut transaction, &spec.target, made, &mut notes)
            .await?;
        sums.read += unreadable;
        sums.skipped += unreadable;
        sums.unreadable += unreadable + parts;
        let (id, unit) = Self::unit(at, page.next, sums);
        let findings = notes.findings(at.entity);
        self.target
            .save_in(&mut transaction, &id, &unit, STEP, &findings)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Removes what is gone at the source. None: not possible, since some rows could not
    /// be read and only look as if they were gone.
    async fn sweep(
        &self,
        writer: &Writer<'_>,
        target: &'static Target,
    ) -> Result<Option<usize>, CopyError> {
        let entity = format!("{PREFIX}{}", target.entity);
        let units = self.target.units(&entity).await?;
        let unreadable = |unit: &Unit| {
            unit.cursor
                .as_ref()
                .and_then(|cursor| cursor["unreadable"].as_i64())
                > Some(0)
        };
        if units.values().any(unreadable) {
            return Ok(None);
        }
        // Counted, since what the first part has found is needed if a later one fails.
        let mut part = units.keys().filter(|name| name.starts_with("gone")).count();
        let mut all = 0;
        loop {
            let mut notes = Notes::default();
            let mut transaction = self.pool().begin().await?;
            let count = writer.sweep(&mut transaction, target, &mut notes).await?;
            if count == 0 {
                return Ok(Some(all + part));
            }
            all += count;
            part += 1;
            let id = UnitId::new(&entity, format!("gone{part:06}"));
            let findings = notes.findings(target.entity);
            self.target
                .save_in(&mut transaction, &id, &done(), STEP, &findings)
                .await?;
            transaction.commit().await?;
        }
    }

    /// Members of projects do not have a table at the source that says the same.
    async fn project_members(&self) -> Result<(), CopyError> {
        let entity = PROJECT_MEMBERS.entity;
        let Some(mut at) = self.start(entity).await? else {
            return Ok(());
        };
        let writer = Writer {
            source: self.target.source(),
            run: &self.run,
            returned: self.returned,
        };
        let of = |(id, project): (&i64, &Project)| {
            let rows = project.members.iter().map(|(user, is_admin)| {
                json!({
                    "project_id": id, "organization_id": project.organisation,
                    "user_id": user, "is_admin": is_admin,
                })
            });
            rows.collect::<Vec<Value>>()
        };
        let rows: Vec<Value> = self.env.access.iter().flat_map(of).collect();
        let done = usize::try_from(at.page).unwrap_or_default();
        for part in rows.chunks(500).skip(done) {
            let made = part.iter().map(|row| Made {
                id: format!("{}/{}", row["project_id"], row["user_id"]),
                rows: row.as_object().cloned().into_iter().collect(),
            });
            let mut notes = Notes::default();
            let mut transaction = self.pool().begin().await?;
            let sums = writer
                .write(
                    &mut transaction,
                    &PROJECT_MEMBERS,
                    made.collect(),
                    &mut notes,
                )
                .await?;
            let (id, unit) = Self::unit(&mut at, None, sums);
            let findings = notes.findings(entity);
            self.target
                .save_in(&mut transaction, &id, &unit, STEP, &findings)
                .await?;
            transaction.commit().await?;
        }
        self.sweep(&writer, &PROJECT_MEMBERS).await?;
        self.end(entity).await
    }

    async fn summary(&self) -> Result<Section, CopyError> {
        let mut section = Section::new(STEP, "Copied");
        let mut rows = Vec::new();
        for entity in entities() {
            let units = self.target.units(&entity).await?;
            let sum = |of: fn(&Unit) -> i64| units.values().map(of).sum::<i64>();
            rows.push(vec![
                json!(entity.trim_start_matches(PREFIX)),
                json!(sum(|unit| unit.read)),
                json!(sum(|unit| unit.written)),
                json!(sum(|unit| unit.skipped)),
            ]);
        }
        let columns = ["what", "read", "copied", "left out"];
        section.whole_table("Rows", &columns, rows);
        Ok(section)
    }
}

fn done() -> Unit {
    Unit {
        completed_at: Some(Utc::now()),
        ..Unit::default()
    }
}
