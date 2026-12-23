//! `migrate verify`: compares what was copied with the source, after `migrate copy`.
//!
//! - Counts: every row that was read is there or was left out for a reason, and still is.
//! - Persons: a sample of each environment, with ids and properties.
//! - Flags: the same evaluator with the rows of the source and with those of the target.
//! - Insights: every one that was saved is there with a query.
//! - What sends messages: still off, so that nobody gets one twice.
//!
//! Events and recordings are compared by their own copy.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use app_core::ids::TeamId;
use app_flags::evaluate::{self, Evaluation, Selection, Stored, Subject};
use app_flags::matching::{Settings, person_created_at_key};
use app_flags::model::{CohortRow, Definitions, FlagRow};
use app_flags::store::{Deadline, read_stored};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::check::{Ctx, answer};
use crate::cli::Say;
use crate::config::Config;
use crate::convert::{CohortRow as OldCohort, convert_cohort};
use crate::copy::{self, CopyError};
use crate::progress::{Progress as _, TargetProgress, Unit, UnitId};
use crate::report::{Found, Report, Section};
use crate::source::{Source, SourceError, ident};

pub const STEP: &str = "verify";
/// Persons of each environment that are compared.
const SAMPLE: i64 = 300;

pub async fn run(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    say: &Say,
) -> Result<Report, CopyError> {
    let started = Utc::now();
    if !copy::is_done(target).await? {
        return Err(CopyError::Stop(
            "`migrate copy` has not run to its end. Run it first".into(),
        ));
    }
    let ctx = Ctx::new(config, source, target, say).await?;
    let mut sections = Vec::new();
    target.forget(&[STEP]).await?;
    for (id, title) in [
        ("counts", "Rows"),
        ("persons", "Persons"),
        ("flags", "Results of flags"),
        ("insights", "Insights"),
        ("sending", "What sends messages"),
    ] {
        say(title);
        let mut section = Section::new(id, title);
        match id {
            "counts" => counts(&ctx, target, &mut section).await?,
            "persons" => persons(&ctx, target, &mut section).await?,
            "flags" => flags(&ctx, target, &mut section).await?,
            "insights" => insights(&ctx, target, &mut section).await?,
            _ => sending(target, &mut section).await?,
        }
        let unit = Unit {
            cursor: serde_json::to_value(&section).ok(),
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        target
            .save(&UnitId::new(STEP, id), &unit, STEP, &section.findings)
            .await?;
        sections.push(section);
    }
    let unit = Unit {
        completed_at: Some(Utc::now()),
        ..Unit::default()
    };
    target
        .save(&UnitId::new(STEP, copy::RUN), &unit, STEP, &[])
        .await?;
    target.finish(STEP).await?;
    let mut findings = target.findings().await?;
    findings.retain(|finding| finding.step == STEP);
    Ok(Report::new(
        STEP,
        &config.source_name,
        started,
        sections,
        findings,
    ))
}

async fn counts(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let mut rows = Vec::new();
    for (entity, table, source) in copy::sources(ctx) {
        let units = target.units(&entity).await?;
        let sum = |of: fn(&Unit) -> i64| units.values().map(of).sum::<i64>();
        let (read, written) = (sum(|unit| unit.read), sum(|unit| unit.written));
        let skipped = sum(|unit| unit.skipped);
        let name = entity.trim_start_matches(copy::PREFIX).to_owned();
        if read != written + skipped {
            let reason = "rows that were read are neither copied nor left out for a reason";
            section.block(&name, "", reason, (read - written - skipped).abs());
        }
        // Rows that this copy has written and that are not there any more.
        let gone = match copy::written(&name) {
            Some(of) => Some(of.missing(target).await?),
            None => None,
        };
        if let Some(gone) = gone.filter(|gone| *gone > 0) {
            let reason = "were copied and then deleted at the new instance";
            section.info(&name, "", reason, gone);
        }
        let now = answer(section, &source, ctx.count(&source, "true").await)?;
        if let Some(now) = now.filter(|now| !now.estimated && now.rows != read) {
            let reason = "the source has another number of rows now. `migrate copy` brings them";
            section.info(&name, "", reason, (now.rows - read).abs());
        }
        let here: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) FROM {}",
            ident(table)
        )))
        .fetch_one(target.pool())
        .await?;
        rows.push(vec![
            json!(name),
            now.map_or(Value::Null, Into::into),
            json!(written),
            json!(skipped),
            json!(here),
        ]);
    }
    let columns = [
        "what",
        "at the source now",
        "copied",
        "left out",
        "here now",
    ];
    section.whole_table("Rows", &columns, rows);
    Ok(())
}

/// Until the cutover only the old instance sends alerts, reports and events.
async fn sending(target: &TargetProgress, section: &mut Section) -> Result<(), CopyError> {
    let mut early: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (what, id) in copy::paused::early(target.pool()).await? {
        early.entry(what).or_default().push(id);
    }
    for (what, ids) in early {
        let reason = "were switched on here before the cutover, while the old instance sends the \
                      same: people can get messages twice";
        section.warn(&what, "", reason, Found::of(ids));
    }
    let sql =
        "SELECT what, count(*), count(started_at) FROM migration_paused GROUP BY 1 ORDER BY 1";
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(sql).fetch_all(target.pool()).await?;
    let rows = rows
        .into_iter()
        .map(|(what, all, started)| vec![json!(what), json!(all), json!(started)]);
    let columns = ["what", "on at the source", "started here by the cutover"];
    section.table(
        "Alerts, subscriptions and destinations",
        &columns,
        rows.collect(),
    );
    Ok(())
}

/// A person as the source has it.
struct Sampled {
    id: i64,
    uuid: Uuid,
    created_at: DateTime<Utc>,
    properties: Map<String, Value>,
    /// The first one, and whether it has others too.
    distinct_id: Option<String>,
}

async fn teams(target: &TargetProgress) -> Result<Vec<(i64, i64, String)>, CopyError> {
    let sql = "SELECT id, project_id, timezone FROM teams ORDER BY id";
    Ok(sqlx::query_as(sql).fetch_all(target.pool()).await?)
}

/// Persons from all over the table: the next ones after numbers that are evenly apart.
async fn sample(ctx: &Ctx<'_>, team: i64) -> Result<Vec<Sampled>, SourceError> {
    let table = ident(&ctx.schema.person_table);
    let live = if ctx.schema.has(&ctx.schema.person_table, "is_deleted") {
        "AND NOT p.is_deleted"
    } else {
        ""
    };
    let ids = "posthog_persondistinctid";
    let live_id = if ctx.schema.has(ids, "is_deleted") {
        "AND NOT coalesce(d.is_deleted, false)"
    } else {
        ""
    };
    let sql = format!(
        "WITH ends AS (SELECT min(id) AS low, max(id) AS high FROM {table} WHERE team_id = $1), \
         picked AS (SELECT DISTINCT n.id FROM ends, generate_series(0, {SAMPLE} - 1) s, \
           LATERAL (SELECT p.id FROM {table} p WHERE p.team_id = $1 {live} \
             AND p.id >= low + (high - low) * s / ({SAMPLE} - 1) ORDER BY p.id LIMIT 1) n) \
         SELECT p.id::bigint, p.uuid, p.created_at, p.properties::text, \
           (SELECT d.distinct_id::text FROM {ids} d WHERE d.person_id = p.id {live_id} \
            ORDER BY d.id LIMIT 1) \
         FROM {table} p JOIN picked ON picked.id = p.id WHERE p.team_id = $1 ORDER BY p.id"
    );
    type Row = (i64, Uuid, DateTime<Utc>, String, Option<String>);
    let rows: Vec<Row> = ctx.source.persons.query(sql).bind(team).all().await?;
    let rows = rows
        .into_iter()
        .map(|(id, uuid, created_at, text, distinct_id)| {
            let (row, _) = copy::Old::read(&text)?;
            Some(Sampled {
                id,
                uuid,
                created_at,
                properties: row.0,
                distinct_id,
            })
        });
    Ok(rows.flatten().collect())
}

async fn persons(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let mut rows = Vec::new();
    for (team, ..) in teams(target).await? {
        let Some(sample) = answer(section, "persons", sample(ctx, team).await)? else {
            continue;
        };
        let uuids: Vec<Uuid> = sample.iter().map(|person| person.uuid).collect();
        let ids: Vec<Option<String>> = sample.iter().map(|p| p.distinct_id.clone()).collect();
        // By uuid, or by the id if the person was merged into another one here.
        let found: Vec<(Uuid, Option<Value>, bool)> = sqlx::query_as(
            "SELECT w.uuid, coalesce(p.properties, m.properties), \
             w.distinct_id IS NULL OR d.person_id IS NOT DISTINCT FROM coalesce(p.id, m.id) \
             FROM unnest($2::uuid[], $3::text[]) w (uuid, distinct_id) \
             LEFT JOIN persons p ON p.team_id = $1 AND p.uuid = w.uuid \
             LEFT JOIN merged_persons g ON g.team_id = $1 AND g.uuid = w.uuid \
             LEFT JOIN persons m ON m.team_id = $1 AND m.id = g.person_id \
             LEFT JOIN person_distinct_ids d ON d.team_id = $1 AND d.distinct_id = w.distinct_id",
        )
        .bind(team)
        .bind(&uuids)
        .bind(&ids)
        .fetch_all(target.pool())
        .await?;
        let found: HashMap<Uuid, (Option<Value>, bool)> = { found }
            .into_iter()
            .map(|(uuid, p, ok)| (uuid, (p, ok)))
            .collect();
        let (mut lost, mut detached) = (Vec::new(), Vec::new());
        let (mut lacking, mut other) = (Vec::new(), Vec::new());
        // Two persons can have the same uuid there, and are one here.
        let mut seen = HashMap::new();
        for person in &sample {
            *seen.entry(person.uuid).or_insert(0) += 1;
        }
        for person in &sample {
            let Some((Some(here), is_same)) = found.get(&person.uuid) else {
                lost.push(person.uuid);
                continue;
            };
            if !is_same {
                detached.push(person.uuid);
            }
            if person.properties.keys().any(|key| here.get(key).is_none()) {
                lacking.push(person.uuid);
            } else if seen[&person.uuid] == 1
                && person
                    .properties
                    .iter()
                    .any(|(key, value)| here.get(key) != Some(value))
            {
                other.push(person.uuid);
            }
        }
        rows.push(vec![
            json!(team),
            json!(sample.len()),
            json!(lost.len()),
            json!(detached.len()),
            json!(lacking.len()),
            json!(other.len()),
        ]);
        let item = format!("environment {team}");
        let reason = "persons of the sample are not here. New ones since the copy, or deleted \
                      here? `migrate copy` brings them";
        section.block("persons", &item, reason, Found::of(&lost));
        let reason = "persons of the sample do not have their distinct id here";
        section.block("persons", &item, reason, Found::of(&detached));
        let reason = "persons of the sample lack a property that they have at the source";
        section.block("persons", &item, reason, Found::of(&lacking));
        let reason = "persons of the sample have another value here. A property that changed at the \
                      source after the first copy keeps its older value until an event sets it";
        section.warn("persons", &item, reason, Found::of(&other));
    }
    let columns = [
        "environment",
        "compared",
        "not here",
        "without their id",
        "lack a property",
        "another value",
    ];
    section.table("Sample of persons", &columns, rows);
    Ok(())
}

type Rows = (Vec<FlagRow>, Vec<CohortRow>);

/// Flags and cohorts as the source has them.
async fn source_rows(ctx: &Ctx<'_>, team: i64, project: i64) -> Result<Rows, CopyError> {
    const FLAGS: &str = "posthog_featureflag";
    let sql = format!("SELECT to_jsonb(f)::text FROM {FLAGS} f WHERE team_id = $1 AND NOT deleted");
    let texts: Vec<(String,)> = ctx.source.postgres.query(sql).bind(team).all().await?;
    let mut contexts: HashMap<i64, Vec<String>> = HashMap::new();
    const LINKS: &str = "posthog_featureflagevaluationcontext";
    if ctx.has_table(LINKS) && ctx.has_table("posthog_evaluationcontext") {
        let sql = format!(
            "SELECT l.feature_flag_id::bigint, c.name::text FROM {LINKS} l \
             JOIN posthog_evaluationcontext c ON c.id = l.evaluation_context_id"
        );
        let rows: Vec<(i64, String)> = ctx.pg(LINKS, sql).all().await?;
        for (flag, name) in rows {
            contexts.entry(flag).or_default().push(name);
        }
    }
    let flags = texts.iter().filter_map(|(text,)| {
        let (row, _) = copy::Old::read(text)?;
        let id = row.number("id")?;
        let mut filters = row.get("filters").clone();
        // The oldest form has only a percentage, in a column.
        let has_groups = filters["groups"].is_array() || filters.get("version").is_some();
        if let (false, Some(percentage)) = (has_groups, row.number("rollout_percentage")) {
            filters = json!({"groups": [{"properties": [], "rollout_percentage": percentage}]});
        }
        Some(FlagRow {
            id,
            key: row.any_text(&["key"]).to_owned(),
            name: String::new(),
            active: row.is("active"),
            ensure_experience_continuity: row.is("ensure_experience_continuity"),
            version: 1,
            evaluation_runtime: row.text("evaluation_runtime").unwrap_or("all").to_owned(),
            bucketing_identifier: row
                .text("bucketing_identifier")
                .unwrap_or("distinct_id")
                .to_owned(),
            evaluation_contexts: contexts.remove(&id).unwrap_or_default(),
            has_encrypted_payloads: row.is("has_encrypted_payloads"),
            filters,
            undecodable: None,
        })
    });
    let flags = flags.collect();
    let of_project = if ctx.schema.has("posthog_team", "project_id") {
        "project_id"
    } else {
        "id"
    };
    let sql = format!(
        "SELECT to_jsonb(c)::text FROM posthog_cohort c WHERE NOT coalesce(deleted, false) \
         AND team_id IN (SELECT id FROM posthog_team WHERE {of_project} = $1)"
    );
    let texts: Vec<(String,)> = ctx.source.postgres.query(sql).bind(project).all().await?;
    let cohorts = texts.iter().filter_map(|(text,)| {
        let (row, _) = copy::Old::read(text)?;
        let given = |name: &str| Some(row.get(name)).filter(|value| !value.is_null());
        let is_static = row.is("is_static");
        // Only the evaluator is the same on both sides, and it reads our format.
        let conversion = convert_cohort(OldCohort {
            filters: given("filters"),
            groups: given("groups"),
            query: given("query"),
            is_static,
        });
        Some(CohortRow {
            id: row.number("id")?,
            is_static,
            filters: conversion.value,
            undecodable: false,
        })
    });
    Ok((flags, cohorts.collect()))
}

/// As the server reads them.
async fn target_rows(pool: &PgPool, team: i64, project: i64) -> Result<Rows, CopyError> {
    type Flag = (
        i64,
        String,
        bool,
        bool,
        String,
        String,
        Vec<String>,
        bool,
        Value,
    );
    let flags: Vec<Flag> = sqlx::query_as(
        "SELECT id, key, active, ensure_experience_continuity, evaluation_runtime, \
         bucketing_identifier, evaluation_contexts, has_encrypted_payloads, filters \
         FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL",
    )
    .bind(team)
    .fetch_all(pool)
    .await?;
    let flags = flags.into_iter().map(|row| FlagRow {
        id: row.0,
        key: row.1,
        name: String::new(),
        active: row.2,
        ensure_experience_continuity: row.3,
        version: 1,
        evaluation_runtime: row.4,
        bucketing_identifier: row.5,
        evaluation_contexts: row.6,
        has_encrypted_payloads: row.7,
        filters: row.8,
        undecodable: None,
    });
    let cohorts: Vec<(i64, bool, Value)> = sqlx::query_as(
        "SELECT id, is_static, filters FROM cohorts WHERE project_id = $1 AND deleted_at IS NULL",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let cohorts = cohorts
        .into_iter()
        .map(|(id, is_static, filters)| CohortRow {
            id,
            is_static,
            filters,
            undecodable: false,
        });
    Ok((flags.collect(), cohorts.collect()))
}

/// What the evaluator needs about a person and a set of groups, from the source.
struct Known {
    groups: HashMap<i32, (String, Map<String, Value>)>,
    /// Persons and the static cohorts that they are in.
    cohorts: HashMap<i64, HashSet<i64>>,
    /// Persons, and the id before login by flag.
    ids: HashMap<i64, HashMap<String, String>>,
}

async fn known(ctx: &Ctx<'_>, team: i64, sample: &[Sampled]) -> Result<Known, CopyError> {
    let persons: Vec<i64> = sample.iter().map(|person| person.id).collect();
    let database = &ctx.source.persons;
    let mut out = Known {
        groups: HashMap::new(),
        cohorts: HashMap::new(),
        ids: HashMap::new(),
    };
    if ctx.has_table("posthog_group") {
        let sql = "SELECT DISTINCT ON (group_type_index) group_type_index::int, group_key::text, \
                   group_properties::text FROM posthog_group WHERE team_id = $1 \
                   ORDER BY group_type_index, group_key";
        let rows: Vec<(i32, String, String)> = database.query(sql).bind(team).all().await?;
        for (index, key, text) in rows {
            let properties = copy::Old::read(&text).map(|(row, _)| row.0);
            out.groups
                .insert(index, (key, properties.unwrap_or_default()));
        }
    }
    if ctx.has_table("posthog_cohortpeople") {
        let sql = "SELECT person_id::bigint, cohort_id::bigint FROM posthog_cohortpeople \
                   WHERE person_id = ANY($1)";
        let rows: Vec<(i64, i64)> = database.query(sql).bind(persons.clone()).all().await?;
        for (person, cohort) in rows {
            out.cohorts.entry(person).or_default().insert(cohort);
        }
    }
    if ctx.schema.clickhouse.data("person_static_cohort").is_some() {
        #[derive(serde::Deserialize)]
        struct Row {
            person: Uuid,
            cohort: i64,
        }
        let path = ctx.schema.clickhouse.data("person_static_cohort");
        let path = path.map(crate::schema::ChTable::path).unwrap_or_default();
        let sql = format!(
            "SELECT DISTINCT person_id AS person, toInt64(cohort_id) AS cohort FROM {path} \
             WHERE team_id = {{team:Int64}} AND has({{persons:Array(UUID)}}, person_id)"
        );
        let uuids = sample.iter().map(|person| person.uuid.to_string());
        let query = ctx
            .ch(sql)
            .param("team", team)
            .param_array("persons", uuids);
        let rows: Vec<Row> = query.all().await?;
        let numbers: HashMap<Uuid, i64> = sample.iter().map(|p| (p.uuid, p.id)).collect();
        for row in rows {
            if let Some(person) = numbers.get(&row.person) {
                out.cohorts.entry(*person).or_default().insert(row.cohort);
            }
        }
    }
    if ctx.has_table("posthog_featureflaghashkeyoverride") {
        let sql = "SELECT person_id::bigint, feature_flag_key::text, hash_key::text \
                   FROM posthog_featureflaghashkeyoverride WHERE person_id = ANY($1) \
                   AND hash_key <> '$posthog_cookieless'";
        let rows: Vec<(i64, String, String)> = database.query(sql).bind(persons).all().await?;
        for (person, flag, key) in rows {
            out.ids.entry(person).or_default().insert(flag, key);
        }
    }
    Ok(out)
}

/// Results by flag id.
fn results(definitions: &Definitions, evaluation: Evaluation) -> BTreeMap<i64, String> {
    let list = evaluation.flags.into_iter().map(|(index, outcome)| {
        let flag = &definitions.flags[index];
        let payload = outcome.payload(flag);
        let result = json!([outcome.enabled, outcome.variant, payload]);
        (flag.id, result.to_string())
    });
    list.collect()
}

fn active_only(definitions: &Definitions) -> Selection {
    let off = definitions
        .flags
        .iter()
        .enumerate()
        .filter(|(_, flag)| !flag.active);
    Selection {
        wanted: None,
        left_out: off.map(|(index, _)| index).collect(),
    }
}

async fn flags(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let pool = target.pool();
    let mut table = Vec::new();
    for (team, project, timezone) in teams(target).await? {
        let (old_flags, old_cohorts) = source_rows(ctx, team, project).await?;
        let (new_flags, new_cohorts) = target_rows(pool, team, project).await?;
        let there: BTreeSet<i64> = old_flags.iter().map(|flag| flag.id).collect();
        let here: BTreeSet<i64> = new_flags.iter().map(|flag| flag.id).collect();
        let item = format!("environment {team}");
        let lost: Vec<&i64> = there.difference(&here).collect();
        let reason = "flags of the source are not here";
        section.block("flags", &item, reason, Found::of(lost));
        let types: Vec<(String, i32)> = sqlx::query_as(
            "SELECT group_type, type_index::int FROM group_types WHERE project_id = $1",
        )
        .bind(project)
        .fetch_all(pool)
        .await?;
        let old = Definitions::new(old_flags, old_cohorts, types.clone());
        let new = Definitions::new(new_flags, new_cohorts, types.clone());
        let sample = sample(ctx, team).await?;
        let known = known(ctx, team, &sample).await?;
        let mut groups = Map::new();
        for (name, index) in &types {
            if let Some((key, _)) = known.groups.get(index) {
                groups.insert(name.clone(), json!(key));
            }
        }
        let settings = Settings {
            timezone: timezone.parse().unwrap_or(chrono_tz::Tz::UTC),
            now: Utc::now(),
            explicit_exact: false,
            null_counts_as_not_set: false,
        };
        let mut different: BTreeMap<i64, Vec<Uuid>> = BTreeMap::new();
        let mut compared = 0;
        for person in &sample {
            let Some(distinct_id) = person.distinct_id.clone() else {
                continue;
            };
            let mut subject = Subject {
                device_id: Some(distinct_id.clone()),
                distinct_id,
                groups: groups.clone(),
                ..Subject::default()
            };
            subject.complete();
            let mut properties = person.properties.clone();
            let created = person.created_at.to_rfc3339();
            properties.insert(person_created_at_key(), created.into());
            let stored = Stored {
                person_properties: properties,
                group_properties: { known.groups.iter() }
                    .map(|(index, (_, properties))| (*index, properties.clone()))
                    .collect(),
                static_cohorts: known.cohorts.get(&person.id).cloned().unwrap_or_default(),
                ids: known.ids.get(&person.id).cloned().unwrap_or_default(),
                ..Stored::default()
            };
            let selection = active_only(&old);
            let needs = evaluate::needs(&old, &selection, &subject);
            let before = evaluate::evaluate(&old, &selection, &subject, &needs, &stored, settings);
            let selection = active_only(&new);
            let needs = evaluate::needs(&new, &selection, &subject);
            let deadline = Deadline::after(Duration::from_secs(20));
            let stored = read_stored(pool, TeamId(team), &new, &subject, &needs, deadline).await;
            if stored.properties_failed || stored.ids_failed {
                return Err(CopyError::Stop("the target could not read a person".into()));
            }
            let after = evaluate::evaluate(&new, &selection, &subject, &needs, &stored, settings);
            let before = results(&old, before);
            let after = results(&new, after);
            compared += 1;
            for (flag, result) in &before {
                if after.get(flag).is_some_and(|now| now != result) {
                    different.entry(*flag).or_default().push(person.uuid);
                }
            }
        }
        table.push(vec![
            json!(team),
            json!(there.len()),
            json!(new.flags.iter().filter(|flag| flag.active).count()),
            json!(compared),
            json!(different.len()),
        ]);
        for (flag, persons) in different {
            let reason = "gives another result here for persons of the sample. Changed since the \
                          copy, on either side? Then copy again or accept it";
            section.block("flags", &format!("flag {flag}"), reason, Found::of(persons));
        }
        // `check` has already asked about those that nobody can read.
        if new.unreadable && !old.unreadable {
            let reason = "active flags cannot be read here, so SDKs keep their last values";
            section.block("flags", &item, reason, 1);
        }
    }
    let columns = [
        "environment",
        "flags",
        "evaluated",
        "persons compared",
        "flags with another result",
    ];
    section.table("Flags", &columns, table);
    Ok(())
}

async fn insights(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let sql = "SELECT i.id::bigint FROM posthog_dashboarditem i \
               WHERE NOT coalesce(i.deleted, false) AND i.saved ORDER BY i.id";
    let there: Vec<(i64,)> = ctx.pg("posthog_dashboarditem", sql).all().await?;
    let sql = "SELECT id, coalesce(query->'source'->>'kind', query->>'kind', ''), \
               coalesce(query->'source'->>'query', query->>'query') \
               FROM insights WHERE deleted_at IS NULL";
    let here: Vec<(i64, String, Option<String>)> =
        sqlx::query_as(sql).fetch_all(target.pool()).await?;
    let ids: HashSet<i64> = here.iter().map(|row| row.0).collect();
    let teams: HashSet<i64> = teams(target)
        .await?
        .into_iter()
        .map(|team| team.0)
        .collect();
    let mut lost: Vec<i64> = there
        .iter()
        .map(|row| row.0)
        .filter(|id| !ids.contains(id))
        .collect();
    if !lost.is_empty() {
        let sql =
            "SELECT id::bigint, team_id::bigint FROM posthog_dashboarditem WHERE id = ANY($1)";
        let owners: Vec<(i64, i64)> = ctx.source.postgres.query(sql).bind(lost).all().await?;
        let copied = owners.into_iter().filter(|(_, team)| teams.contains(team));
        lost = copied.map(|(id, _)| id).collect();
    }
    let reason = "saved insights of the source are not here";
    section.block("insights", "", reason, Found::of(&lost));
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut empty, mut broken) = (Vec::new(), Vec::new());
    for (id, kind, sql) in &here {
        *kinds.entry(kind).or_default() += 1;
        if kind.is_empty() {
            empty.push(*id);
        }
        if let Some(sql) = sql.as_ref().filter(|_| kind == "HogQLQuery")
            && app_query::hogql::parse_query(sql).is_err()
        {
            broken.push(*id);
        }
    }
    let reason = "insights have no query, there or here";
    section.info("insights", "", reason, Found::of(empty));
    let reason = "insights with SQL that the new instance cannot read. They will show an error";
    section.warn("insights", "", reason, Found::of(broken));
    let rows = kinds
        .into_iter()
        .map(|(kind, count)| vec![json!(kind), json!(count)]);
    section.table("Insights by kind", &["kind", "insights"], rows.collect());
    Ok(())
}
