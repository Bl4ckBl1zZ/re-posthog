//! `migrate verify`: compares what was copied with the source, after `migrate copy`.
//!
//! - Counts: every row that was read is there or was left out for a reason, and still is.
//! - Content: every copied row is as it was written, and secrets can be opened. See [`rows`].
//! - Persons: every one, with ids and properties. See [`persons`].
//! - Groups: every one, with a list of those that differ. See [`groups`].
//! - Flags: the same evaluator with the rows of the source and with those of the target.
//!   If asked for, also those of the old server.
//! - Insights: every one that was saved is there with a query, and gives the same numbers
//!   for a time that is over. See [`api`].
//! - What sends messages: still off, so that nobody gets one twice.
//!
//! Events and recordings are compared by their own copy.

mod api;
mod groups;
mod persons;
mod rows;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use app_cohorts::health::{Broken, broken};
use app_core::ids::TeamId;
use app_core::json::{has_huge_number, write_exact};
use app_flags::evaluate::{self, Evaluation, Selection, Stored, Subject};
use app_flags::matching::{Settings, person_created_at_key};
use app_flags::model::{CohortRow, Definitions, Flag, FlagRow, Format};
use app_flags::store::{Deadline, read_stored};
use app_persons::PgPersons;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::check::{Ctx, answer};
use crate::cli::Say;
use crate::config::Config;
use crate::convert::{CohortRow as OldCohort, cohort_columns, convert_cohort};
use crate::copy::{self, CopyError};
use crate::progress::{
    Finding, Progress as _, Severity, StoredFinding, TargetProgress, Unit, UnitId,
};
use crate::report::{Found, Report, Section};
use crate::source::{Source, SourceError, ident};

pub const STEP: &str = "verify";
/// Persons of each environment for whom flags are evaluated.
const SAMPLE: i64 = 300;
/// Persons whose properties take more memory than this are left out of it.
const HEAVIEST: usize = 2 << 20;

/// What the person at the terminal has asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The days for which insights are compared, in the time of the project.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Ask the old server for the results of flags too.
    pub old_flags: bool,
}

/// Whether the text of a finding says that something can have come or changed at the source since
/// the copy, so that another copy brings it.
pub fn says_new(text: &str) -> bool {
    text.contains("since the copy?")
}

/// What stands in the way of the end, and another copy may bring.
pub fn is_new(found: StoredFinding) -> Option<Finding> {
    let is_open = found.accepted_at.is_none() && found.finding.severity == Severity::Blocker;
    (is_open && says_new(&found.finding.reason)).then_some(found.finding)
}

pub async fn run(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    options: &Options,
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
        ("content", "Content of rows"),
        ("persons", "Persons"),
        ("groups", "Groups"),
        ("flags", "Results of flags"),
        ("cohorts", "Cohorts"),
        ("insights", "Insights"),
        ("sending", "What sends messages"),
        ("metrics", "Converted metrics of experiments"),
        ("frames", "Code around old errors"),
    ] {
        say(title);
        let mut section = Section::new(id, title);
        match id {
            "counts" => Box::pin(counts(&ctx, target, &mut section)).await?,
            "content" => Box::pin(rows::compare(&ctx, target, &mut section)).await?,
            "persons" => Box::pin(persons::compare(&ctx, target, &mut section)).await?,
            "groups" => Box::pin(groups::compare(&ctx, target, &mut section)).await?,
            "flags" => Box::pin(flags(&ctx, target, options, &mut section)).await?,
            "cohorts" => Box::pin(cohorts(target, &mut section)).await?,
            "insights" => Box::pin(insights(&ctx, target, options, &mut section, say)).await?,
            "sending" => sending(target, &mut section).await?,
            "metrics" => metrics(target, &mut section).await?,
            _ => frames(&ctx, target, &mut section).await?,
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

/// Old metrics count something else than those that were made of them, so nothing is compared.
async fn metrics(target: &TargetProgress, section: &mut Section) -> Result<(), CopyError> {
    let sql = "SELECT e.id, e.name, m->>'name', \
                   m->'converted_from'->>'kind' = 'ExperimentFunnelsQuery' OR m->>'metric_type' = 'funnel' \
               FROM experiments e, jsonb_array_elements(e.metrics || e.metrics_secondary) m \
               WHERE e.deleted_at IS NULL AND m ? 'converted_from' \
               UNION ALL SELECT s.id, 'shared', s.name, s.query->>'metric_type' = 'funnel' \
               FROM experiment_saved_metrics s WHERE s.query ? 'converted_from' ORDER BY 1, 3";
    let rows: Vec<(i64, String, Option<String>, Option<bool>)> =
        sqlx::query_as(sql).fetch_all(target.pool()).await?;
    let reason = "converted, not comparable: PostHog measured them in another way before";
    let ids: Vec<i64> = rows.iter().map(|row| row.0).collect();
    section.info("experiments", "metrics", reason, Found::of(ids));
    let rows = rows.into_iter().map(|(id, experiment, metric, is_funnel)| {
        let kind = if is_funnel == Some(true) {
            "funnel: now against everybody exposed, before against the first step"
        } else {
            "trend: now all events after the first exposure, before those with the variant"
        };
        vec![json!(id), json!(experiment), json!(metric), json!(kind)]
    });
    let columns = ["id", "experiment", "metric", "converted, not comparable"];
    section.table("Converted metrics", &columns, rows.collect());
    Ok(())
}

/// A sample of the frames, by the id that the events have.
async fn frames(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    const TABLE: &str = "posthog_errortrackingstackframe";
    if !ctx.schema.has(TABLE, "context") || !ctx.schema.has(TABLE, "contents") {
        return Ok(());
    }
    let sql = "SELECT f.team_id::bigint, f.contents->>'raw_id', f.context::text FROM posthog_errortrackingstackframe f \
               JOIN posthog_team t ON t.id = f.team_id \
               WHERE jsonb_typeof(f.context) = 'object' AND f.contents->>'raw_id' IS NOT NULL \
               ORDER BY f.id LIMIT 500";
    let rows: Result<Vec<(i64, String, String)>, SourceError> =
        ctx.pg(TABLE, sql.to_owned()).all().await;
    let Some(rows) = answer(section, TABLE, rows)? else {
        return Ok(());
    };
    let known: HashSet<i64> = teams(target)
        .await?
        .into_iter()
        .map(|team| team.0)
        .collect();
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|row| known.contains(&row.0))
        .collect();
    let (mut lost, mut other) = (Vec::new(), Vec::new());
    for (team, id, context) in &rows {
        let same: Option<bool> = sqlx::query_scalar(
            "SELECT context = $3::text::jsonb FROM error_frames WHERE team_id = $1 AND raw_id = $2",
        )
        .bind(team)
        .bind(id)
        .bind(context)
        .fetch_optional(target.pool())
        .await?;
        match same {
            Some(true) => {}
            Some(false) => other.push(id.clone()),
            None => lost.push(id.clone()),
        }
    }
    section.fact("frames compared", rows.len());
    let reason = "have code around them at the source that is not here";
    section.block("error_frames", "", reason, Found::of(lost));
    let reason =
        "have other code around them than at the source: an error of the same place came in since";
    section.info("error_frames", "", reason, Found::of(other));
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

/// Persons of the sample for whom flags are not evaluated.
#[derive(Default)]
struct LeftOut {
    /// Their properties are too large.
    heavy: Vec<Uuid>,
    /// Their properties are no JSON object.
    unreadable: Vec<Uuid>,
}

/// Persons from all over the table: the next ones after numbers that are evenly apart.
async fn sample(ctx: &Ctx<'_>, team: i64) -> Result<(Vec<Sampled>, LeftOut), SourceError> {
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
    let (mut persons, mut left_out) = (Vec::new(), LeftOut::default());
    for (id, uuid, created_at, text, distinct_id) in rows {
        // All of the sample are in memory together.
        if app_core::json::weight(&text) > HEAVIEST {
            left_out.heavy.push(uuid);
        } else if let Some(sent) = copy::Sent::read(&text) {
            persons.push(Sampled {
                id,
                uuid,
                created_at,
                properties: sent.properties,
                distinct_id,
            });
        } else {
            left_out.unreadable.push(uuid);
        }
    }
    Ok((persons, left_out))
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
        let (row, _) = copy::Old::read_exact(text)?;
        let id = row.number("id")?;
        // The oldest form has only a percentage in a column. PostHog does not read it.
        let filters = row.get("filters").clone();
        Some(FlagRow {
            id,
            key: row.any_text(&["key"]).to_owned(),
            name: String::new(),
            active: row.is("active"),
            ensure_experience_continuity: row.is("ensure_experience_continuity"),
            has_experiment: false,
            version: 1,
            evaluation_runtime: row.text("evaluation_runtime").unwrap_or("all").to_owned(),
            bucketing_identifier: row
                .text("bucketing_identifier")
                .unwrap_or("distinct_id")
                .to_owned(),
            evaluation_contexts: contexts.remove(&id).unwrap_or_default(),
            has_encrypted_payloads: row.is("has_encrypted_payloads"),
            undecodable: has_huge_number(&filters).then(|| Format::of_text(&write_exact(&filters))),
            filters,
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
        let (row, _) = copy::Old::read_exact(text)?;
        let given = |name: &str| Some(row.get(name)).filter(|value| !value.is_null());
        let is_static = row.is("is_static");
        // Only the evaluator is the same on both sides, and it reads our format.
        let conversion = convert_cohort(OldCohort {
            filters: given("filters"),
            groups: given("groups"),
            query: given("query"),
            is_static,
        });
        let filters = cohort_columns(conversion.value).0;
        Some(CohortRow {
            id: row.number("id")?,
            is_static,
            undecodable: has_huge_number(&filters),
            filters,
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
        String,
    );
    let flags: Vec<Flag> = sqlx::query_as(
        "SELECT id, key, active, ensure_experience_continuity, evaluation_runtime, \
         bucketing_identifier, evaluation_contexts, has_encrypted_payloads, filters::text \
         FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL",
    )
    .bind(team)
    .fetch_all(pool)
    .await?;
    let flags = flags
        .into_iter()
        .map(|row| (serde_json::from_str(&row.8).ok(), row));
    let flags = flags.map(|(filters, row)| FlagRow {
        id: row.0,
        key: row.1,
        name: String::new(),
        active: row.2,
        ensure_experience_continuity: row.3,
        has_experiment: false,
        version: 1,
        evaluation_runtime: row.4,
        bucketing_identifier: row.5,
        evaluation_contexts: row.6,
        has_encrypted_payloads: row.7,
        undecodable: filters.is_none().then(|| Format::of_text(&row.8)),
        filters: filters.unwrap_or_default(),
    });
    let cohorts: Vec<(i64, bool, String)> = sqlx::query_as(
        "SELECT id, is_static, filters::text FROM cohorts WHERE project_id = $1 AND deleted_at IS NULL",
    )
    .bind(project)
    .fetch_all(pool)
    .await?;
    let cohorts = cohorts
        .into_iter()
        .map(|(id, is_static, filters)| (id, is_static, serde_json::from_str(&filters).ok()))
        .map(|(id, is_static, filters)| CohortRow {
            id,
            is_static,
            undecodable: filters.is_none(),
            filters: filters.unwrap_or_default(),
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
            let sent = copy::Sent::read(&text).unwrap_or_default();
            out.groups.insert(index, (key, sent.properties));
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
/// The result by flag, and how to show it.
fn results(definitions: &Definitions, evaluation: Evaluation) -> BTreeMap<i64, (String, String)> {
    let list = evaluation.flags.into_iter().map(|(index, outcome)| {
        let flag = &definitions.flags[index];
        let payload = outcome.payload(flag);
        let result = json!([outcome.enabled, outcome.variant, payload]);
        let shown = shown(outcome.enabled, outcome.variant.as_deref(), outcome.code);
        (flag.id, (result.to_string(), shown))
    });
    list.collect()
}

/// `on, variant a, condition_match`. A payload can hold anything, so it is not shown.
fn shown(enabled: bool, variant: Option<&str>, reason: &str) -> String {
    let state = if enabled { "on" } else { "off" };
    match variant {
        Some(variant) => format!("{state}, variant {variant}, {reason}"),
        None => format!("{state}, {reason}"),
    }
}

/// Persons with another result, by flag, what it was compared with, and both answers.
type Unlike = BTreeMap<(i64, &'static str, String, String), Vec<Uuid>>;

fn show_unlike(section: &mut Section, unlike: Unlike, flags: &[Flag]) {
    /// Persons that are named.
    const NAMED: usize = 5;
    if unlike.is_empty() {
        return;
    }
    let rows = unlike
        .into_iter()
        .map(|((id, with, there, here), persons)| {
            let key = flags.iter().find(|flag| flag.id == id);
            let there_here_same = there == here;
            let named: Vec<&Uuid> = persons.iter().take(NAMED).collect();
            vec![
                json!(id),
                json!(key.map(|flag| &flag.key)),
                json!(with),
                json!(there),
                json!(if there_here_same {
                    format!("{here}, with another payload")
                } else {
                    here
                }),
                json!(persons.len()),
                json!(named),
            ]
        });
    let columns = [
        "flag",
        "key",
        "compared with",
        "there",
        "here",
        "persons",
        "some of them",
    ];
    section.table("Flags with another result", &columns, rows.collect());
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
    options: &Options,
    section: &mut Section,
) -> Result<(), CopyError> {
    /// Persons of each environment for whom the old server is asked.
    const ASKED: usize = 50;
    let pool = target.pool();
    let mut table = Vec::new();
    let mut servers = None;
    if options.old_flags {
        servers = api::servers(ctx.config, section).await?;
        if servers.is_none() {
            let reason =
                "the old server was not asked for flags: that needs MIGRATE_SOURCE_API_URL";
            section.warn("flags", "", reason, 1);
        }
    }
    let sql = "SELECT id, api_token FROM teams";
    let tokens: Vec<(i64, String)> = sqlx::query_as(sql).fetch_all(pool).await?;
    let tokens: HashMap<i64, String> = tokens.into_iter().collect();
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
        let (sample, left_out) = sample(ctx, team).await?;
        let is_any =
            !(sample.is_empty() && left_out.heavy.is_empty() && left_out.unreadable.is_empty());
        let reason = "persons were left out of the sample for flags, since their properties would \
                      take more than 2 MB of memory each. The comparison of all persons includes them";
        section.info("flags", &item, reason, Found::of(left_out.heavy));
        let reason = "persons were left out of the sample for flags, since their properties are no \
                      JSON object";
        section.info("flags", &item, reason, Found::of(left_out.unreadable));
        let nameless = sample.iter().filter(|person| person.distinct_id.is_none());
        let reason = "persons were left out of the sample for flags, since they have no distinct \
                      id, so no app can ask for them";
        section.info(
            "flags",
            &item,
            reason,
            Found::of(nameless.map(|person| person.uuid)),
        );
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
        let mut at_server: BTreeMap<String, Vec<Uuid>> = BTreeMap::new();
        let mut unlike = Unlike::new();
        let mut failing: BTreeMap<i64, Vec<Uuid>> = BTreeMap::new();
        let mut failing_there: BTreeMap<i64, Vec<Uuid>> = BTreeMap::new();
        let mut answers = 0;
        let (mut asked, mut silent) = (0, 0_i64);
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
            if let Some((server, _)) = servers.as_ref().filter(|_| asked < ASKED) {
                asked += 1;
                let id = &subject.distinct_id;
                match api::old_flags(ctx, server, &tokens[&team], id, &groups).await? {
                    None => silent += 1,
                    Some(before) => {
                        let evaluated = after.flags.iter().map(|(index, _)| &new.flags[*index]);
                        answers += evaluated
                            .filter(|flag| before.contains_key(&flag.key))
                            .count();
                        for (index, outcome) in &after.flags {
                            let flag = &new.flags[*index];
                            let payload = json!(outcome.payload(flag));
                            let variant = outcome.variant.as_deref();
                            let now = api::result(outcome.enabled, variant, &payload);
                            // Some are only for other SDKs, and not in the answer.
                            if let Some(before) = before.get(&flag.key)
                                && before.result != now
                            {
                                let there = &before.result;
                                let there =
                                    shown(there[0] == true, there[1].as_str(), &before.reason);
                                let here = shown(outcome.enabled, variant, outcome.code);
                                let key = (flag.id, "the old server", there, here);
                                unlike.entry(key).or_default().push(person.uuid);
                                at_server
                                    .entry(flag.id.to_string())
                                    .or_default()
                                    .push(person.uuid);
                            }
                        }
                    }
                }
            }
            let failed_there = before.flags.iter().filter(|(_, outcome)| outcome.failed);
            let failed_there: HashSet<i64> = failed_there
                .map(|(index, _)| old.flags[*index].id)
                .collect();
            for (index, outcome) in &after.flags {
                if outcome.failed {
                    let id = new.flags[*index].id;
                    let failing = match failed_there.contains(&id) {
                        true => &mut failing_there,
                        false => &mut failing,
                    };
                    failing.entry(id).or_default().push(person.uuid);
                }
            }
            let before = results(&old, before);
            let after = results(&new, after);
            compared += 1;
            for (flag, result) in &before {
                if let Some(now) = after.get(flag).filter(|now| now.0 != result.0) {
                    let key = (*flag, "its rows", result.1.clone(), now.1.clone());
                    unlike.entry(key).or_default().push(person.uuid);
                    different.entry(*flag).or_default().push(person.uuid);
                }
            }
        }
        let active = new.flags.iter().filter(|flag| flag.active).count();
        if compared == 0 && is_any {
            let reason = "active flags were not compared, since all persons of the sample were left \
                          out. The notes say why";
            section.warn("flags", &item, reason, active as i64);
        }
        table.push(vec![
            json!(team),
            json!(there.len()),
            json!(active),
            json!(compared),
            json!(different.len()),
            json!(asked as i64 - silent),
            json!(answers),
        ]);
        show_unlike(section, unlike, &new.flags);
        for (flag, persons) in failing {
            let reason = "cannot be evaluated here for persons of the sample, so apps get no result \
                          for it. Look at its conditions and cohorts at the source";
            section.block("flags", &format!("flag {flag}"), reason, Found::of(persons));
        }
        for (flag, persons) in failing_there {
            let reason = "cannot be evaluated for persons of the sample, neither at the source nor \
                          here, so apps get no result for it. Look at its conditions and cohorts";
            section.warn("flags", &format!("flag {flag}"), reason, Found::of(persons));
        }
        for (flag, persons) in at_server {
            let reason = "gives another result here than the old server for persons of the sample";
            section.block("flags", &format!("flag {flag}"), reason, Found::of(persons));
        }
        let reason = "requests for flags got no answer from the old server, or one with errors";
        section.warn("flags", &item, reason, silent);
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
        "asked at the old server",
        "results compared with it",
    ];
    section.table("Flags", &columns, table);
    Ok(())
}

/// Cohorts that cannot be calculated here. Their pages say why.
async fn cohorts(target: &TargetProgress, section: &mut Section) -> Result<(), CopyError> {
    let persons = PgPersons::new(target.pool().clone());
    let mut table = Vec::new();
    // The environments of a project share them.
    let mut failing_there = BTreeSet::new();
    for (team, ..) in teams(target).await? {
        let broken = broken(target.pool(), &persons, TeamId(team)).await;
        let broken = broken.map_err(|error| CopyError::Stop(error.to_string()))?;
        let item = format!("environment {team}");
        let (as_before, broken_here): (Vec<_>, Vec<_>) =
            { broken.iter() }.partition(|cohort| cohort.was_broken);
        failing_there.extend(as_before.into_iter().map(|cohort| cohort.id));
        let (used, unused): (Vec<_>, Vec<_>) =
            { broken_here.into_iter() }.partition(|cohort| !cohort.flags.is_empty());
        let ids = |list: Vec<&Broken>| Found::of(list.iter().map(|cohort| cohort.id));
        let reason = "cannot be calculated here, and flags use them. Their pages say why";
        section.block("cohorts", &item, reason, ids(used));
        let reason = "cannot be calculated here. They keep the members that they have. Their \
                      pages say why";
        section.warn("cohorts", &item, reason, ids(unused));
        let rows = broken.into_iter();
        table.extend(rows.map(|cohort| vec![json!(team), json!(cohort.id), json!(cohort.flags)]));
    }
    let reason = "have a number above 1e308. They cannot be calculated, neither at the source nor \
                  here, and flags that use them fail on both sides";
    section.warn("cohorts", "", reason, Found::of(failing_there));
    let columns = ["environment", "cohort", "flags that use it"];
    section.table("Cohorts that cannot be calculated", &columns, table);
    Ok(())
}

async fn insights(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    options: &Options,
    section: &mut Section,
    say: &Say,
) -> Result<(), CopyError> {
    let sql = "SELECT i.id::bigint FROM posthog_dashboarditem i \
               WHERE NOT coalesce(i.deleted, false) AND i.saved ORDER BY i.id";
    let there: Vec<(i64,)> = ctx.pg("posthog_dashboarditem", sql).all().await?;
    let sql = "SELECT team_id, id, coalesce(query->'source'->>'kind', query->>'kind', '') AS kind, \
               query, \
               name, coalesce(imported_filters->>'outcome' IN ('kept_only', 'failed'), false) \
                   AS is_incomplete, imported_filters->'lost' AS lost \
               FROM insights WHERE deleted_at IS NULL ORDER BY id";
    let here: Vec<api::Saved> = sqlx::query_as(sql).fetch_all(target.pool()).await?;
    let ids: HashSet<i64> = here.iter().map(|row| row.id).collect();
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
    for api::Saved {
        id, kind, query, ..
    } in &here
    {
        let sql = query["source"]["query"]
            .as_str()
            .or(query["query"].as_str());
        *kinds.entry(kind).or_default() += 1;
        if kind.is_empty() {
            empty.push(*id);
        }
        if sql.is_some_and(|sql| kind == "HogQLQuery" && !can_read(sql)) {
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
    let incomplete = here.iter().filter(|row| row.is_incomplete);
    let incomplete: Vec<_> = incomplete.collect();
    let reason = "insights lost a part in the move, so their numbers can be wrong. They never \
                  count as equal. See the table of lost parts";
    let numbers = incomplete.iter().map(|row| row.id);
    section.warn("insights", "", reason, Found::of(numbers));
    if !incomplete.is_empty() {
        let rows = incomplete.iter().map(|row| {
            let parts = row.lost.as_ref().and_then(Value::as_array);
            let parts = parts.into_iter().flatten().map(|part| {
                let text = |key: &str| part[key].as_str().unwrap_or_default();
                format!("{}: {}", text("path"), text("message"))
            });
            let parts: Vec<_> = parts.collect();
            vec![json!(row.id), json!(row.name), json!(parts.join("; "))]
        });
        let columns = ["insight", "name", "lost parts"];
        section.whole_table("Insights that lost a part", &columns, rows.collect());
    }
    // New ones of this instance have nothing to be compared with.
    let there: HashSet<i64> = there.into_iter().map(|(id,)| id).collect();
    let saved = here.into_iter().filter(|row| there.contains(&row.id));
    api::insights(ctx, target, options, saved.collect(), section, say).await
}

/// Whether the new instance understands the SQL of an insight. What its names mean is not
/// checked: that depends on the filters and variables too.
fn can_read(sql: &str) -> bool {
    app_query::hogql::parse_query(sql).is_ok()
}

#[cfg(test)]
mod tests {
    use super::can_read;

    #[test]
    fn sql_of_insights_can_be_read() {
        for sql in [
            "SELECT count() FROM events WHERE {filters}",
            "WITH signups AS (
               SELECT distinct_id AS account, min(timestamp) AS joined
               FROM events WHERE event = 'user_signed_up' GROUP BY distinct_id
               HAVING {filters(joined AS timestamp)}
             ), steps AS (SELECT *, arrayJoin([1, 7, 30]) AS d FROM signups)
             SELECT d, countIf(joined + toIntervalDay(d) < now() - INTERVAL 1 DAY) > 0 AS x
             FROM steps GROUP BY d",
            "SELECT 1 FROM persons WHERE {filters(created_at AS timestamp, properties.plan AS 'plan', null AS email)}",
            "SELECT count() FROM events WHERE {filters.previous(timestamp AS timestamp)}",
        ] {
            assert!(can_read(sql), "{sql}");
        }
        for sql in [
            "SELECT count() FROM events WHERE {filters(timestamp)}",
            "SELECT count() FROM events WHERE {filters()}",
            "SELECT count() FROM events WHERE {filters(a AS timestamp, b AS timestamp)}",
        ] {
            assert!(!can_read(sql), "{sql}");
        }
    }
}
