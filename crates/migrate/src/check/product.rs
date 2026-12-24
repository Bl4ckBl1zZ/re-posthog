//! Insights, dashboards, cohorts, flags and actions: which forms are in use, and
//! which of them the new instance does not know. See page 06.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use sqlx::Row as _;

use super::accounts::ids;
use super::formats::Formats;
use super::{CheckError, Ctx};
use crate::convert::{
    CohortRow, FlagRow, OldForms, convert_action, convert_cohort, convert_dashboard_filters,
    convert_flag, convert_insight, convert_tile_overrides,
};
use crate::left_out;
use crate::report::{Found, Section};
use crate::source::SourceError;
use crate::source::paging::Keyset;

/// What is counted, and the ids of the things it is in.
#[derive(Default)]
struct Tally(BTreeMap<String, BTreeSet<i64>>);

impl Tally {
    fn add(&mut self, what: impl Into<String>, id: i64) {
        self.0.entry(what.into()).or_default().insert(id);
    }

    fn table(self, section: &mut Section, title: &str, columns: [&str; 3]) {
        let rows = self
            .0
            .into_iter()
            .map(|(what, list)| vec![json!(what), json!(list.len()), json!(ids(list))]);
        section.table(title, &columns, rows.collect());
    }
}

/// Query kinds of v1, with their newest version. A kind in a newer version than this
/// may mean something else.
const KINDS: &[(&str, i64)] = &[
    ("TrendsQuery", 4),
    ("FunnelsQuery", 2),
    ("RetentionQuery", 2),
    ("PathsQuery", 1),
    ("HogQLQuery", 1),
];

const OPERATORS: &[&str] = &[
    "exact",
    "is_not",
    "icontains",
    "not_icontains",
    "starts_with",
    "not_starts_with",
    "ends_with",
    "not_ends_with",
    "regex",
    "not_regex",
    "gt",
    "gte",
    "lt",
    "lte",
    "is_set",
    "is_not_set",
    "is_date_exact",
    "is_date_before",
    "is_date_after",
    "between",
    "not_between",
    "min",
    "max",
    "in",
    "not_in",
    "is_cleaned_path_exact",
    "is_cleaned_path_not_exact",
    "flag_evaluates_to",
    "semver_eq",
    "semver_neq",
    "semver_gt",
    "semver_gte",
    "semver_lt",
    "semver_lte",
    "semver_tilde",
    "semver_caret",
    "semver_wildcard",
    "icontains_multi",
    "not_icontains_multi",
];

/// Types of property filters in v1. 6.4.
const FILTER_TYPES: &[&str] = &[
    "event",
    "events",
    "person",
    "cohort",
    "precalculated-cohort",
    "static-cohort",
    "group",
    "element",
    "session",
    "hogql",
    "feature",
    "event_metadata",
    "person_metadata",
];

/// Every object in a JSON value that looks like a property filter.
fn filters<'a>(value: &'a Value, found: &mut Vec<&'a Map<String, Value>>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| filters(item, found)),
        Value::Object(map) => {
            if map.contains_key("key")
                && (map.contains_key("operator") || map.contains_key("value"))
            {
                found.push(map);
            }
            map.values().for_each(|item| filters(item, found));
        }
        _ => {}
    }
}

fn text<'a>(map: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    map.get(name).and_then(Value::as_str)
}

/// The query inside its wrappers.
fn unwrap(query: &Value) -> &Value {
    match (query["kind"].as_str(), &query["source"]) {
        (Some("InsightVizNode" | "DataVisualizationNode" | "DataTableNode"), source)
            if source.is_object() =>
        {
            unwrap(source)
        }
        _ => query,
    }
}

/// Whether SQL names a table. Good enough to point at insights to look at.
fn names_table(sql: &str, table: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
    sql.split(|c| !word(c))
        .any(|part| part.eq_ignore_ascii_case(table))
}

pub async fn insights(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_dashboarditem";
    let tiles = "SELECT DISTINCT insight_id::bigint FROM posthog_dashboardtile \
                 WHERE insight_id IS NOT NULL AND NOT coalesce(deleted, false)";
    let tiles: Vec<(i64,)> = ctx.pg("posthog_dashboardtile", tiles).all().await?;
    let tiles: BTreeSet<i64> = tiles.into_iter().map(|row| row.0).collect();
    let warehouse = warehouse_tables(ctx, section).await?;
    let names = &ctx.config.left_out_events;
    let with_names = left_out::actions(ctx, names).await?;
    let mut users = Vec::new();

    let columns = ["id", "name", "filters", "query", "saved", "deleted"];
    let has_derived = ctx.schema.has(TABLE, "derived_name");
    let old_link = ctx.schema.has(TABLE, "dashboard_id");
    let mut columns = columns.to_vec();
    if has_derived {
        columns.push("derived_name");
    }
    if old_link {
        columns.push("dashboard_id");
    }
    let pages = Keyset::new(TABLE, &columns, &[("id", "bigint")], 500);
    let mut after = None;
    let (mut live, mut deleted, mut history) = (0, 0, 0);
    let (mut both, mut empty) = (Vec::new(), Vec::new());
    let mut kinds = Tally::default();
    let mut unsupported = Tally::default();
    let mut legacy = Tally::default();
    let mut newer = Tally::default();
    let mut operators = Tally::default();
    let mut types = Tally::default();
    let mut warehouse_users = BTreeSet::new();
    let mut other_databases = BTreeSet::new();
    let mut formats = Formats::default();
    let mut unreadable = Vec::new();
    let mut lost_parts = Vec::new();
    loop {
        let page = pages.page(&ctx.source.postgres, after.as_ref()).await?;
        for row in &page.rows {
            let id: i64 = row
                .try_get::<i64, _>("id")
                .or_else(|_| row.try_get::<i32, _>("id").map(i64::from))
                .unwrap_or_default();
            if row.try_get("deleted").unwrap_or(false) {
                deleted += 1;
                continue;
            }
            let linked = old_link
                && row
                    .try_get::<Option<i64>, _>("dashboard_id")
                    .or_else(|_| {
                        row.try_get::<Option<i32>, _>("dashboard_id")
                            .map(|n| n.map(i64::from))
                    })
                    .is_ok_and(|id| id.is_some());
            if !row.try_get("saved").unwrap_or(true) && !tiles.contains(&id) && !linked {
                history += 1;
                continue;
            }
            live += 1;
            let (Ok(query), Ok(old)) = (json_in(row, "query"), json_in(row, "filters")) else {
                unreadable.push(id);
                continue;
            };
            let result = convert_insight(query.as_ref(), old.as_ref());
            formats.add("insights", id, &result);
            let (query, old) = (query.unwrap_or_default(), old.unwrap_or_default());
            let name = || {
                let name = |column| {
                    let name = row.try_get::<Option<String>, _>(column).ok().flatten();
                    name.filter(|name| !name.trim().is_empty())
                };
                let name = name("name").or_else(|| name("derived_name"));
                name.unwrap_or_else(|| "(without a name)".into())
            };
            let is_new = query["kind"].is_string();
            let used = if is_new { &query } else { &old };
            if let Some(how) = left_out::used_in(used, names, &with_names) {
                users.push((id, name(), how));
            }
            let has_old = old.get("insight").is_some()
                || old.get("events").is_some()
                || old.get("actions").is_some();
            let kind = unwrap(&query)["kind"].as_str();
            if has_old || kind.is_some() {
                let name = name();
                for part in &result.lost {
                    let place = json!(part.path);
                    lost_parts.push(vec![json!(id), json!(name), place, json!(part.message)]);
                }
            }
            let Some(kind) = kind else {
                if has_old {
                    legacy.add(
                        old["insight"].as_str().unwrap_or("TRENDS").to_uppercase(),
                        id,
                    );
                    note_filters(&old, id, &mut operators, &mut types);
                } else {
                    empty.push(id);
                }
                continue;
            };
            if has_old {
                both.push(id);
            }
            kinds.add(kind, id);
            let inner = unwrap(&query);
            match KINDS.iter().find(|(name, _)| *name == kind) {
                None => unsupported.add(kind, id),
                Some((_, newest)) if inner["version"].as_i64().unwrap_or(1) > *newest => {
                    newer.add(format!("{kind} {}", inner["version"]), id);
                }
                Some(_) => {}
            }
            if let Some(sql) = inner["query"].as_str().filter(|_| kind == "HogQLQuery") {
                if warehouse.iter().any(|table| names_table(sql, table)) {
                    warehouse_users.insert(id);
                }
                if inner["connectionId"].is_string() {
                    other_databases.insert(id);
                }
            }
            if serde_json::to_string(inner).is_ok_and(|text| text.contains("\"DataWarehouseNode\""))
            {
                warehouse_users.insert(id);
            }
            note_filters(&query, id, &mut operators, &mut types);
        }
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    section.fact("insights", live);
    users_of_left_out(section, "insights", users);
    if !lost_parts.is_empty() {
        let columns = ["insight", "name", "part", "why it is lost"];
        let title = "Insights that lose a part, so that their numbers can be wrong";
        section.whole_table(title, &columns, lost_parts);
    }
    section.warn(
        "insights",
        &ids(&unreadable),
        UNREADABLE,
        Found::of(&unreadable),
    );
    section.skip("insights", "deleted at the source", deleted);
    section.skip(
        "insights",
        "never saved and on no dashboard (old history)",
        history,
    );
    let columns = ["kind", "insights", "ids"];
    for (kind, list) in &unsupported.0 {
        let reason = "insights of a kind that the new instance does not show yet. They are kept";
        section.warn("insights", kind, reason, Found::of(list));
    }
    for (kind, list) in &newer.0 {
        let reason = "insights in a newer version of the query format than we know. They are kept \
                      as they are, and may not show";
        section.warn("insights", kind, reason, Found::of(list));
    }
    for (kind, list) in &legacy.0 {
        let reason = "insights only in the old filter format. They are converted, and may be blank \
                      at the source";
        if matches!(kind.as_str(), "TRENDS" | "FUNNELS" | "RETENTION" | "PATHS") {
            section.info("insights", kind, reason, Found::of(list));
        } else {
            let reason = "insights only in the old filter format, of a kind that is not shown yet";
            section.warn("insights", kind, reason, Found::of(list));
        }
    }
    section.info(
        "insights",
        "",
        "insights in both formats. The new one is used",
        Found::of(both),
    );
    if !empty.is_empty() {
        let reason = "insights without any query. They are copied empty";
        section.warn("insights", &ids(&empty), reason, Found::of(&empty));
    }
    let reason = "insights that read data warehouse tables, which the new instance does not have. \
                  They will fail";
    section.warn(
        "insights",
        &ids(&warehouse_users),
        reason,
        Found::of(&warehouse_users),
    );
    let reason = "insights that query another database. They will fail";
    section.warn(
        "insights",
        &ids(&other_databases),
        reason,
        Found::of(&other_databases),
    );
    unknown(section, "insights", &operators, OPERATORS, "operator");
    unknown(section, "insights", &types, FILTER_TYPES, "filter type");
    kinds.table(section, "Insights by kind", columns);
    legacy.table(section, "Insights only in the old format", columns);
    operators.table(
        section,
        "Operators in insights",
        ["operator", "insights", "ids"],
    );
    dashboards(ctx, section, &mut formats).await?;
    formats.report(section);
    Ok(())
}

/// JSON that Postgres takes and we do not is an error: numbers above 1e308, deep nesting.
/// An older source can lack the column.
fn json_in(row: &sqlx::postgres::PgRow, column: &str) -> Result<Option<Value>, sqlx::Error> {
    match row.try_get(column) {
        Err(sqlx::Error::ColumnNotFound(_)) => Ok(None),
        value => value,
    }
}

const UNREADABLE: &str = "have JSON that this program cannot read: a number above 1e308, or more \
                          than 128 levels. They cannot be converted and would be lost: repair them \
                          at the source, or accept it";

fn note_filters(value: &Value, id: i64, operators: &mut Tally, types: &mut Tally) {
    let mut found = Vec::new();
    filters(value, &mut found);
    for filter in found {
        if let Some(operator) = text(filter, "operator") {
            operators.add(operator, id);
        }
        if let Some(kind) = text(filter, "type") {
            types.add(kind, id);
        }
    }
}

/// Warns about values that the new instance does not know.
fn unknown(section: &mut Section, entity: &str, used: &Tally, known: &[&str], what: &str) {
    for (value, list) in used
        .0
        .iter()
        .filter(|(value, _)| !known.contains(&value.as_str()))
    {
        let reason = format!("unknown {what}. What uses it will not work");
        section.warn(entity, value, &reason, Found::of(list));
    }
}

/// Names of tables that only the data warehouse has.
async fn warehouse_tables(ctx: &Ctx<'_>, section: &mut Section) -> Result<Vec<String>, CheckError> {
    const MOST: usize = 5000;
    let mut names = Vec::new();
    for table in [
        "posthog_datawarehousesavedquery",
        "posthog_datawarehousetable",
    ] {
        if ctx.schema.has(table, "name") {
            let live = if ctx.schema.has(table, "deleted") {
                "NOT coalesce(deleted, false)"
            } else {
                "true"
            };
            let sql = format!("SELECT DISTINCT name::text FROM {table} WHERE {live} LIMIT {MOST}");
            let rows: Vec<(String,)> = ctx.pg(table, sql).all().await?;
            section.whole_list(table, &rows, MOST);
            names.extend(rows.into_iter().map(|row| row.0));
        }
    }
    Ok(names)
}

/// Reads one JSON column. The second list has the ids of rows that cannot be read.
async fn json_of(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &str,
    column: &str,
) -> Result<(Vec<(i64, Value)>, Vec<i64>), CheckError> {
    if !ctx.schema.has(table, column) {
        return Ok((Vec::new(), Vec::new()));
    }
    let sql = format!(
        "SELECT id::bigint, {column}::text FROM {table} WHERE NOT coalesce(deleted, false) \
         AND {column} IS NOT NULL ORDER BY id LIMIT {MOST}"
    );
    let rows: Vec<(i64, String)> = ctx.pg(table, sql).all().await?;
    section.whole_list(&format!("{table}.{column}"), &rows, MOST);
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for (id, text) in rows {
        match serde_json::from_str(&text) {
            Ok(value) => good.push((id, value)),
            Err(_) => bad.push(id),
        }
    }
    Ok((good, bad))
}

async fn dashboards(
    ctx: &Ctx<'_>,
    section: &mut Section,
    formats: &mut Formats,
) -> Result<(), CheckError> {
    let list = json_of(ctx, section, "posthog_dashboard", "filters").await?;
    for (id, filters) in &list.0 {
        formats.add("dashboards", *id, &convert_dashboard_filters(filters));
    }
    section.warn("dashboards", &ids(&list.1), UNREADABLE, Found::of(&list.1));
    let list = json_of(ctx, section, "posthog_dashboardtile", "filters_overrides").await?;
    for (id, overrides) in &list.0 {
        formats.add("dashboard tiles", *id, &convert_tile_overrides(overrides));
    }
    section.warn(
        "dashboard tiles",
        &ids(&list.1),
        UNREADABLE,
        Found::of(&list.1),
    );
    let live = ctx
        .count("posthog_dashboard", "NOT coalesce(deleted, false)")
        .await?;
    let deleted = ctx.count("posthog_dashboard", "deleted").await?;
    section.fact("dashboards", live);
    section.skip("dashboards", "deleted at the source", deleted.rows);
    const TILES: &str = "posthog_dashboardtile";
    let gone = ctx.count(TILES, "deleted").await?;
    section.skip("dashboard tiles", "deleted at the source", gone.rows);
    if ctx.schema.has("posthog_dashboard", "is_shared") {
        let count = ctx
            .found("posthog_dashboard", "is_shared AND share_token IS NOT NULL")
            .await?;
        section.warn(
            "dashboards",
            "",
            "dashboards shared in the oldest way",
            count,
        );
    }
    if ctx.has_table("posthog_quickfiltercontext") {
        let elsewhere = "id IN (SELECT quick_filter_id FROM posthog_quickfiltercontext \
                         WHERE context IN ('error-tracking-issue-filters', 'logs-filters'))";
        let count = ctx.found("posthog_quickfilter", elsewhere).await?;
        let reason = "quick filters of the lists of errors and logs are kept but not shown. \
                      Those lists have their own filters";
        section.warn("dashboards", "", reason, count);
    }
    const LINKS: &str = "posthog_sharingconfiguration";
    if ctx.has_table(LINKS) {
        section.fact("public links", ctx.count(LINKS, "enabled").await?);
        let kinds = ["dashboard_id", "insight_id", "recording_id"];
        let kinds = kinds
            .into_iter()
            .filter(|column| ctx.schema.has(LINKS, column));
        let kinds: Vec<&str> = kinds.collect();
        if !kinds.is_empty() {
            let other = format!("enabled AND num_nonnulls({}) = 0", kinds.join(", "));
            let count = ctx.found(LINKS, &other).await?;
            let reason =
                "public links to things that the new instance does not have. They stop working";
            section.warn("dashboards", LINKS, reason, count);
        }
    }
    Ok(())
}

/// Flags and cohorts are read up to this number.
const MOST: usize = 20_000;

type Flag = (i64, Value, Option<i64>, bool, String, String, bool);
type StoredFlag = (i64, String, Option<i64>, bool, String, String, bool, bool);

pub async fn flags(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_featureflag";
    let has = |name: &str, instead: &str| {
        if ctx.schema.has(TABLE, name) {
            name.to_owned()
        } else {
            instead.to_owned()
        }
    };
    let live = format!("NOT {}", has("deleted", "false"));
    let deleted = ctx.count(TABLE, &has("deleted", "false")).await?;
    section.skip("flags", "deleted at the source", deleted.rows);
    let sql = format!(
        "SELECT id::bigint, coalesce(filters::text, 'null'), {}::bigint, active, \
         coalesce({}::text, 'all'), coalesce({}::text, 'distinct_id'), coalesce({}, false), \
         coalesce({}, false) \
         FROM {TABLE} WHERE {live} ORDER BY id LIMIT {MOST}",
        has("rollout_percentage", "NULL"),
        has("evaluation_runtime", "'all'"),
        has("bucketing_identifier", "'distinct_id'"),
        has("ensure_experience_continuity", "false"),
        has("has_encrypted_payloads", "false"),
    );
    let stored: Vec<StoredFlag> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list("flags", &stored, MOST);
    let old = OldForms::read(ctx).await?;
    let mut formats = Formats::default();
    let (mut flags, mut unreadable) = (Vec::<Flag>::new(), Vec::new());
    let mut huge = Vec::new();
    for (id, filters, column, active, runtime, bucket, keeps, encrypted) in stored {
        // As the copy reads them.
        let Some((filters, is_huge)) = app_core::json::read_exact(&filters) else {
            unreadable.push(id);
            continue;
        };
        if is_huge {
            huge.push(id);
        }
        #[allow(clippy::cast_precision_loss)]
        let row = FlagRow {
            filters: &filters,
            rollout_percentage: column.map(|percentage| percentage as f64),
            has_encrypted_payloads: encrypted,
            old,
        };
        formats.add("flags", id, &convert_flag(row));
        flags.push((id, filters, column, active, runtime, bucket, keeps));
    }
    section.block(
        "flags",
        &ids(&unreadable),
        UNREADABLE,
        Found::of(&unreadable),
    );
    section.warn("flags", &ids(&huge), HUGE_FLAG, Found::of(&huge));
    formats.report(section);
    section.fact("flags", flags.len());
    section.fact("active flags", flags.iter().filter(|flag| flag.3).count());
    section.fact(
        "flags that keep their value over a login",
        flags.iter().filter(|f| f.6).count(),
    );
    let mut forms = Tally::default();
    let mut operators = Tally::default();
    let mut types = Tally::default();
    let mut values = Tally::default();
    for (id, filters_json, column, _, runtime, bucket, _) in &flags {
        let id = *id;
        for form in flag_forms(filters_json, *column) {
            forms.add(form, id);
        }
        if !matches!(runtime.as_str(), "all" | "server" | "client") {
            values.add(format!("runtime {runtime}"), id);
        }
        if !matches!(bucket.as_str(), "distinct_id" | "device_id") {
            values.add(format!("bucketing by {bucket}"), id);
        }
        note_filters(filters_json, id, &mut operators, &mut types);
    }
    for (form, severity_is_stop, reason) in [
        (
            FORM_TWO,
            true,
            "flags with filters in version 2 (rules), which the new instance does not evaluate. Apps \
             would get no value: change them to the usual form at the source, or accept it",
        ),
        (
            FORM_ODD,
            true,
            "flags whose filters have an unknown form. Apps would get no value: save them again at \
             the source, or accept it",
        ),
        (
            FORM_COLUMN,
            false,
            "flags in the oldest form, with only a percentage in a column. Check their values after the copy",
        ),
    ] {
        if let Some(list) = forms.0.get(form) {
            if severity_is_stop {
                section.block("flags", &ids(list), reason, Found::of(list));
            } else {
                section.warn("flags", &ids(list), reason, Found::of(list));
            }
        }
    }
    // A flag that is read wrongly gives another value to users, so these stop.
    let known_types = ["person", "cohort", "group", "flag", "person_metadata"];
    let odd = operators
        .0
        .iter()
        .filter(|(name, _)| !OPERATORS.contains(&name.as_str()));
    let odd = odd.map(|(name, list)| (format!("operator {name}"), list));
    let odd = odd.chain(
        types
            .0
            .iter()
            .filter(|(name, _)| !known_types.contains(&name.as_str()))
            .map(|(name, list)| (format!("filter type {name}"), list)),
    );
    let odd = odd.chain(values.0.iter().map(|(name, list)| (name.clone(), list)));
    for (what, list) in odd {
        let reason = "flags with a condition that the new instance does not know. Users could get \
                      another value: change the condition at the source, or accept it";
        section.block(
            "flags",
            &format!("{what}: {}", ids(list)),
            reason,
            Found::of(list),
        );
    }
    behavioural(ctx, section, &flags).await?;
    forms.table(section, "Forms of flags", ["form", "flags", "ids"]);
    operators.table(section, "Operators in flags", ["operator", "flags", "ids"]);
    if ctx.schema.has(TABLE, "rollback_conditions") {
        let condition = format!(
            "active AND {live} AND coalesce(rollback_conditions::text, 'null') NOT IN ('null', '[]', '{{}}')"
        );
        let found = ctx.found(TABLE, &condition).await?;
        let reason = "active flags with a condition that switches them off by itself, such as more \
                      errors. Older versions of PostHog do that, newer ones no longer. The new instance \
                      does not: watch these flags, or make an alert and switch them off by hand";
        section.warn("flags", "rollback_conditions", reason, found);
    }
    if ctx.has_table("posthog_scheduledchange") {
        let waiting = "executed_at IS NULL";
        let count = ctx.found("posthog_scheduledchange", waiting).await?;
        let reason = "planned changes that are not done yet. After the copy they happen on both \
                      sides, or only on one if the copy is older than the plan";
        section.warn("flags", "posthog_scheduledchange", reason, count);
    }
    if ctx.has_table("posthog_featureflagoverride") {
        let count = ctx.count("posthog_featureflagoverride", "true").await?.rows;
        section.info(
            "flags",
            "posthog_featureflagoverride",
            "old overrides that nothing reads",
            count,
        );
    }
    Ok(())
}

async fn actions(
    ctx: &Ctx<'_>,
    section: &mut Section,
    formats: &mut Formats,
) -> Result<(), CheckError> {
    const STEPS: &str = "posthog_actionstep";
    let mut old: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    if ctx.has_table(STEPS) {
        let sql = format!(
            "SELECT action_id::bigint, to_jsonb(s)::text FROM {STEPS} s ORDER BY id LIMIT {MOST}"
        );
        let rows: Vec<(i64, String)> = ctx.pg(STEPS, sql).all().await?;
        section.whole_list("steps of actions", &rows, MOST);
        for (action, step) in rows {
            let step = serde_json::from_str(&step).unwrap_or_default();
            old.entry(action).or_default().push(step);
        }
    }
    let sql = format!(
        "SELECT id::bigint, {}::text FROM posthog_action WHERE NOT coalesce(deleted, false) \
         ORDER BY id LIMIT {MOST}",
        if ctx.schema.has("posthog_action", "steps_json") {
            "steps_json"
        } else {
            "NULL"
        }
    );
    let rows: Vec<(i64, Option<String>)> = ctx.pg("posthog_action", sql).all().await?;
    section.whole_list("actions", &rows, MOST);
    let mut unreadable = Vec::new();
    for (id, steps) in rows {
        let Ok(steps) = steps
            .as_deref()
            .map(serde_json::from_str::<Value>)
            .transpose()
        else {
            unreadable.push(id);
            continue;
        };
        let legacy = old.get(&id).map_or(&[][..], Vec::as_slice);
        formats.add("actions", id, &convert_action(steps.as_ref(), legacy));
    }
    section.block(
        "actions",
        &ids(&unreadable),
        UNREADABLE,
        Found::of(&unreadable),
    );
    Ok(())
}

/// Cohorts that a value names anywhere.
fn cohorts_in(value: &Value) -> Vec<i64> {
    let mut found = Vec::new();
    match value {
        Value::Array(items) => found.extend(items.iter().flat_map(cohorts_in)),
        Value::Object(map) => {
            let kind = text(map, "type").unwrap_or_default();
            if matches!(kind, "cohort" | "static-cohort" | "precalculated-cohort") {
                found.extend(map.get("value").and_then(cohort_id));
            }
            found.extend(map.values().flat_map(cohorts_in));
        }
        _ => {}
    }
    found
}

fn cohort_id(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

pub const HUGE_COHORT: &str = "have a number above 1e308 in their criteria. PostHog cannot calculate \
                               them, and this instance does not either: they are copied as they \
                               are, have no members here, and flags that use them fail as before";
pub const HUGE_FLAG: &str = "have a number above 1e308. PostHog cannot read them, and this instance \
                             does not either: they are copied as they are, and give no answer as \
                             before";

/// Cohorts with a text that names the flags that use them, also through other cohorts.
pub async fn named_with_flags<T: ToString>(
    ctx: &Ctx<'_>,
    cohorts: &[T],
) -> Result<Vec<(String, String)>, SourceError> {
    if cohorts.is_empty() {
        return Ok(Vec::new());
    }
    let referring = async |table: &'static str, more: &str| -> Result<Vec<_>, SourceError> {
        let sql = format!(
            "SELECT id::bigint, coalesce(filters::text, 'null') FROM {table} \
             WHERE NOT coalesce(deleted, false) AND filters::text LIKE '%cohort%' {more} ORDER BY id"
        );
        let rows: Vec<(i64, String)> = ctx.pg(table, sql).all().await?;
        let rows = rows.into_iter().map(|(id, text)| {
            let filters = app_core::json::read_exact(&text).map_or(Value::Null, |read| read.0);
            (id, cohorts_in(&filters))
        });
        Ok(rows.collect())
    };
    let others = referring("posthog_cohort", "AND NOT is_static").await?;
    let flags = referring("posthog_featureflag", "").await?;
    let named = cohorts.iter().map(|cohort| {
        let cohort = cohort.to_string();
        let mut users: BTreeSet<i64> = cohort.parse().into_iter().collect();
        loop {
            let more = others.iter().filter(|(id, uses)| {
                !users.contains(id) && uses.iter().any(|id| users.contains(id))
            });
            let more: Vec<i64> = more.map(|(id, _)| *id).collect();
            if more.is_empty() {
                break;
            }
            users.extend(more);
        }
        let used = flags
            .iter()
            .filter(|(_, uses)| uses.iter().any(|id| users.contains(id)));
        let used: Vec<i64> = used.map(|(id, _)| *id).collect();
        let item = match used.is_empty() {
            true => format!("{cohort}, used by no flag"),
            false => format!("{cohort}, used by the flags {}", ids(&used)),
        };
        (cohort, item)
    });
    Ok(named.collect())
}

/// Whether the members of a cohort depend on events.
fn is_behavioural(filters: &Value, groups: &Value) -> bool {
    fn within(value: &Value) -> bool {
        match value {
            Value::Array(items) => items.iter().any(within),
            Value::Object(map) => {
                matches!(text(map, "type"), Some("behavioral" | "lifecycle"))
                    || map.values().any(within)
            }
            _ => false,
        }
    }
    if !filters["properties"].is_null() {
        return within(&filters["properties"]);
    }
    let set = |value: &Value| !value.is_null() && value != "";
    let mut groups = groups.as_array().into_iter().flatten();
    groups.any(|group| set(&group["action_id"]) || set(&group["event_id"]))
}

/// The new instance cannot use such cohorts in flags, also not through other cohorts.
async fn behavioural(
    ctx: &Ctx<'_>,
    section: &mut Section,
    flags: &[Flag],
) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_cohort";
    let groups = if ctx.schema.has(TABLE, "groups") {
        "groups"
    } else {
        "NULL::jsonb"
    };
    // Members of a static one are a list, whatever its filters say.
    let sql = format!(
        "SELECT id::bigint, coalesce(filters::text, 'null'), coalesce({groups}::text, 'null') \
         FROM {TABLE} WHERE NOT is_static ORDER BY id LIMIT {MOST}"
    );
    let rows: Vec<(i64, String, String)> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list("cohorts in flags", &rows, MOST);
    // One that cannot be read is a blocker of its own, in the check of the cohorts.
    let read = |text: String| app_core::json::read_exact(&text).map_or(Value::Null, |read| read.0);
    let rows = rows
        .into_iter()
        .map(|(id, filters, groups)| (id, read(filters), read(groups)));
    let cohorts: BTreeMap<i64, (bool, Vec<i64>)> = rows
        .map(|(id, filters, groups)| {
            let mut refers = cohorts_in(&filters);
            refers.extend(cohorts_in(&groups));
            (id, (is_behavioural(&filters, &groups), refers))
        })
        .collect();
    let mut users = Tally::default();
    let mut all = BTreeSet::new();
    for flag in flags {
        let mut next = cohorts_in(&flag.1);
        let mut seen = BTreeSet::new();
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some((is_behavioural, refers)) = cohorts.get(&id) {
                if *is_behavioural {
                    users.add(id.to_string(), flag.0);
                    all.insert(flag.0);
                }
                next.extend(refers);
            }
        }
    }
    if !all.is_empty() {
        let reason = "flags with a cohort whose members depend on events, also through another \
                      cohort. The new instance cannot use those in flags. Change the flags, or \
                      make static copies of the cohorts";
        section.block("flags", &ids(&all), reason, Found::of(&all));
    }
    let title = "Cohorts in flags whose members depend on events";
    users.table(section, title, ["cohort", "flags", "ids"]);
    Ok(())
}

const FORM_TWO: &str = "format 2 (rules)";
const FORM_ODD: &str = "unknown";
const FORM_COLUMN: &str = "only the column rollout_percentage";

/// Which old and new forms a flag uses. 6.7.
fn flag_forms(filters: &Value, column: Option<i64>) -> Vec<&'static str> {
    let Some(map) = filters.as_object() else {
        return vec![FORM_ODD];
    };
    if map.contains_key("rules") || map.get("version").is_some_and(|version| version != 1) {
        return vec![FORM_TWO];
    }
    let mut forms = Vec::new();
    match map.get("groups") {
        Some(Value::Array(_)) => forms.push("groups"),
        Some(Value::Null) | None if map.contains_key("properties") => {
            forms.push("properties without groups");
        }
        Some(Value::Null) | None if column.is_some() => forms.push(FORM_COLUMN),
        Some(Value::Null) | None => forms.push("no conditions"),
        Some(_) => forms.push(FORM_ODD),
    }
    let set = |name: &str| {
        map.get(name).is_some_and(|value| match value {
            Value::Null => false,
            Value::Array(items) => !items.is_empty(),
            Value::Object(map) => !map.is_empty(),
            _ => true,
        })
    };
    for (name, form) in [
        ("multivariate", "variants"),
        ("payloads", "payloads"),
        ("holdout", "holdout"),
        ("holdout_groups", "holdout_groups (old)"),
        ("super_groups", "super_groups (old)"),
        ("feature_enrollment", "early access"),
        ("aggregation_group_type_index", "by group"),
    ] {
        if set(name) {
            forms.push(form);
        }
    }
    forms
}

/// Kinds of conditions on behaviour. 6.6.
const BEHAVIOURS: &[&str] = &[
    "performed_event",
    "performed_event_multiple",
    "performed_event_first_time",
    "performed_event_sequence",
    "performed_event_regularly",
    "stopped_performing_event",
    "restarted_performing_event",
];

/// Conditions of a cohort: kind, or `None` for one that we do not know.
fn conditions(value: &Value, found: &mut Vec<Result<String, String>>, refers: &mut Vec<i64>) {
    match value {
        Value::Array(items) => items
            .iter()
            .for_each(|item| conditions(item, found, refers)),
        Value::Object(map) => {
            let kind = text(map, "type").unwrap_or_default();
            let is_group = matches!(kind, "AND" | "OR") && map.contains_key("values");
            if is_group || (!map.contains_key("key") && kind.is_empty()) {
                map.values()
                    .for_each(|item| conditions(item, found, refers));
                return;
            }
            found.push(match kind {
                "person" | "person_metadata" => Ok(kind.to_owned()),
                "cohort" | "static-cohort" | "precalculated-cohort" => {
                    refers.extend(map.get("value").and_then(cohort_id));
                    Ok("cohort".into())
                }
                "behavioral" => {
                    let behaviour = text(map, "value").unwrap_or_default();
                    if BEHAVIOURS.contains(&behaviour) {
                        Ok(behaviour.to_owned())
                    } else {
                        Err(format!("behavioral {behaviour}"))
                    }
                }
                other => Err(format!("type {other}")),
            });
        }
        _ => {}
    }
}

/// PostHog converts a cohort in the oldest form only if each group is usable.
fn old_groups_are_usable(groups: &Value) -> bool {
    let set = |group: &Value, name: &str| match &group[name] {
        Value::Null => false,
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::String(text) => !text.is_empty(),
        _ => true,
    };
    groups.as_array().is_some_and(|groups| {
        groups.iter().all(|group| {
            ["properties", "action_id", "event_id"]
                .iter()
                .any(|name| set(group, name))
        })
    })
}

/// Cohorts that refer to themselves, also through others.
fn cycles(refers: &BTreeMap<i64, Vec<i64>>) -> Vec<i64> {
    let reaches = |start: i64| {
        let mut seen = BTreeSet::new();
        let mut next = refers.get(&start).cloned().unwrap_or_default();
        while let Some(id) = next.pop() {
            if id == start {
                return true;
            }
            if seen.insert(id) {
                next.extend(refers.get(&id).into_iter().flatten());
            }
        }
        false
    };
    refers.keys().copied().filter(|id| reaches(*id)).collect()
}

/// Says by name what counts without the events that the user does not want.
fn users_of_left_out(
    section: &mut Section,
    entity: &str,
    users: Vec<(i64, String, left_out::Use)>,
) {
    if users.is_empty() {
        return;
    }
    let reason = "count events that are left out on the user's order (MIGRATE_LEAVE_OUT_EVENTS), so \
                  they show less of the time before the move. A table in this part lists them by \
                  name";
    section.warn(
        entity,
        "",
        reason,
        Found::of(users.iter().map(|user| user.0)),
    );
    let rows = users
        .into_iter()
        .map(|(id, name, how)| vec![json!(id), json!(name), json!(how.text())]);
    let title = format!("Events that are left out: {entity} that use them");
    section.whole_table(&title, &["id", "name", "how"], rows.collect());
}

/// Cohorts by behaviour that ask for an event that the user does not want.
async fn cohorts_of_left_out(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let names = &ctx.config.left_out_events;
    if names.is_empty() {
        return Ok(());
    }
    let actions = left_out::actions(ctx, names).await?;
    let groups = if ctx.schema.has("posthog_cohort", "groups") {
        "groups::text"
    } else {
        "NULL::text"
    };
    let sql = format!(
        "SELECT id::bigint, coalesce(name::text, ''), filters::text, {groups} FROM posthog_cohort \
         WHERE NOT coalesce(deleted, false) AND NOT is_static ORDER BY id"
    );
    type Stored = (i64, String, Option<String>, Option<String>);
    let stored: Vec<Stored> = ctx.pg("posthog_cohort", sql).all().await?;
    let users = stored
        .into_iter()
        .filter_map(|(id, name, filters, groups)| {
            let read = |text: Option<String>| -> Value {
                text.and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default()
            };
            let used = left_out::used_in(&json!([read(filters), read(groups)]), names, &actions)?;
            Some((id, name, used))
        });
    users_of_left_out(section, "cohorts", users.collect());
    Ok(())
}

pub async fn cohorts(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_cohort";
    cohorts_of_left_out(ctx, section).await?;
    let has = |name: &str, instead: &str| {
        if ctx.schema.has(TABLE, name) {
            name.to_owned()
        } else {
            instead.to_owned()
        }
    };
    let deleted = ctx.count(TABLE, "deleted").await?;
    section.skip("cohorts", "deleted at the source", deleted.rows);
    let sql = format!(
        "SELECT id::bigint, coalesce(filters::text, 'null'), coalesce({}::text, 'null'), \
         coalesce({}::text, 'null'), is_static, coalesce({}, 0)::bigint FROM {TABLE} \
         WHERE NOT coalesce(deleted, false) ORDER BY id LIMIT {MOST}",
        has("groups", "NULL::jsonb"),
        has("query", "NULL::jsonb"),
        has("errors_calculating", "0"),
    );
    type Stored = (i64, String, String, String, bool, i64);
    let stored: Vec<Stored> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list("cohorts", &stored, MOST);
    let mut formats = Formats::default();
    let (mut cohorts, mut unreadable) = (Vec::new(), Vec::new());
    let mut huge = Vec::new();
    for (id, filters, groups, query, is_static, errors) in stored {
        // As the copy reads them.
        let read = app_core::json::read_exact;
        let (Some(filters), Some(groups), Some(query)) =
            (read(&filters), read(&groups), read(&query))
        else {
            unreadable.push(id);
            continue;
        };
        if filters.1 || groups.1 || query.1 {
            huge.push(id);
        }
        let (filters, groups, query) = (filters.0, groups.0, query.0);
        let row = CohortRow {
            filters: Some(&filters),
            groups: Some(&groups),
            query: Some(&query),
            is_static,
        };
        formats.add("cohorts", id, &convert_cohort(row));
        cohorts.push((id, filters, groups, query, is_static, errors));
    }
    section.block(
        "cohorts",
        &ids(&unreadable),
        UNREADABLE,
        Found::of(&unreadable),
    );
    for (id, item) in named_with_flags(ctx, &huge).await? {
        section.warn("cohorts", &item, HUGE_COHORT, Found::of([id]));
    }
    section.fact("cohorts", cohorts.len());
    let mut forms = Tally::default();
    let mut kinds = Tally::default();
    let mut odd = Tally::default();
    let mut refers = BTreeMap::new();
    let (mut hopeless, mut failing) = (Vec::new(), Vec::new());
    for (id, filters, groups, query, is_static, errors) in cohorts {
        if errors > 0 {
            failing.push(id);
        }
        if is_static {
            forms.add("static", id);
            continue;
        }
        if query.is_object() {
            forms.add("SQL", id);
            continue;
        }
        let has_groups = groups.as_array().is_some_and(|groups| !groups.is_empty());
        if filters
            .get("properties")
            .is_some_and(|value| !value.is_null())
        {
            forms.add("current", id);
            let (mut found, mut to) = (Vec::new(), Vec::new());
            conditions(&filters["properties"], &mut found, &mut to);
            for kind in found {
                match kind {
                    Ok(kind) => kinds.add(kind, id),
                    Err(kind) => odd.add(kind, id),
                }
            }
            refers.insert(id, to);
        } else if has_groups {
            forms.add("groups (oldest)", id);
            if !old_groups_are_usable(&groups) {
                hopeless.push(id);
            }
        } else {
            forms.add("empty", id);
        }
    }
    for (kind, list) in &odd.0 {
        let reason = "cohorts with a condition that the new instance does not know. Flags that use \
                      them would give other values: change the condition, or accept it";
        section.block(
            "cohorts",
            &format!("{kind}: {}", ids(list)),
            reason,
            Found::of(list),
        );
    }
    if !hopeless.is_empty() {
        let reason = "cohorts in the oldest form with a group that means nothing. They cannot be \
                      converted, and flags that use them would change: repair or delete them";
        section.block("cohorts", &ids(&hopeless), reason, Found::of(&hopeless));
    }
    if let Some(list) = forms.0.get("SQL") {
        let reason = "cohorts made with SQL. They work only if the new instance can run that SQL";
        section.warn("cohorts", &ids(list), reason, Found::of(list));
    }
    let circle = cycles(&refers);
    if !circle.is_empty() {
        let reason = "cohorts that refer to themselves";
        section.warn("cohorts", &ids(&circle), reason, Found::of(&circle));
    }
    if !failing.is_empty() {
        let reason = "cohorts whose calculation fails at the source. Their members there are old, \
                      so counts will differ";
        section.info("cohorts", &ids(&failing), reason, Found::of(&failing));
    }
    forms.table(section, "Forms of cohorts", ["form", "cohorts", "ids"]);
    kinds.table(
        section,
        "Conditions of cohorts",
        ["condition", "cohorts", "ids"],
    );

    actions(ctx, section, &mut formats).await?;
    formats.report(section);
    if ctx.schema.has("posthog_action", "steps_json") {
        section.fact(
            "actions",
            ctx.count("posthog_action", "NOT coalesce(deleted, false)")
                .await?,
        );
        let old = "steps_json IS NULL AND NOT coalesce(deleted, false)";
        let old = ctx.found("posthog_action", old).await?;
        let reason = "actions with steps only in posthog_actionstep, which are read from there";
        section.info("actions", "", reason, old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_forms_of_flags() {
        let form = |text: &str, column| flag_forms(&serde_json::from_str(text).unwrap(), column);
        assert_eq!(form("{}", Some(25)), [FORM_COLUMN]);
        assert_eq!(form("{}", None), ["no conditions"]);
        assert_eq!(form(r#"{"version": 2, "rules": []}"#, None), [FORM_TWO]);
        assert_eq!(
            form(r#"{"groups": [], "payloads": {"true": "1"}}"#, None),
            ["groups", "payloads"]
        );
        assert_eq!(
            form(r#"{"properties": []}"#, None),
            ["properties without groups"]
        );
        assert_eq!(form("null", None), [FORM_ODD]);
        assert_eq!(form(r#"{"groups": 5}"#, None), [FORM_ODD]);
    }

    #[test]
    fn finds_conditions_and_circles() {
        let cohort = json!({"type": "OR", "values": [{"type": "AND", "values": [
            {"type": "person", "key": "a"},
            {"type": "cohort", "key": "id", "value": "7"},
            {"type": "behavioral", "key": "x", "value": "something_new"},
        ]}]});
        let (mut found, mut refers) = (Vec::new(), Vec::new());
        conditions(&cohort, &mut found, &mut refers);
        assert_eq!(found[2], Err("behavioral something_new".into()));
        assert_eq!((found.len(), refers), (3, vec![7]));
        let graph = BTreeMap::from([(1, vec![2]), (2, vec![1, 3]), (3, vec![]), (4, vec![4])]);
        assert_eq!(cycles(&graph), [1, 2, 4]);
    }

    #[test]
    fn knows_cohorts_that_depend_on_events() {
        let none = Value::Null;
        let nested = json!({"properties": {"type": "OR", "values": [{"type": "AND", "values": [
            {"type": "behavioral", "key": "x", "value": "performed_event"}]}]}});
        assert!(is_behavioural(&nested, &none));
        assert!(is_behavioural(
            &none,
            &json!([{"properties": []}, {"action_id": 5}])
        ));
        assert!(is_behavioural(&none, &json!([{"event_id": "$pageview"}])));
        assert!(!is_behavioural(&none, &json!([{"properties": {"a": 1}}])));
        let person = json!({"properties": {"type": "AND", "values": [{"type": "person"}]}});
        // The old form counts only where there is no new one.
        assert!(!is_behavioural(&person, &json!([{"event_id": "x"}])));
    }

    #[test]
    fn a_group_that_means_nothing_spoils_an_old_cohort() {
        assert!(old_groups_are_usable(
            &json!([{"event_id": "x"}, {"properties": {"a": 1}}])
        ));
        assert!(!old_groups_are_usable(&json!([{"event_id": "x"}, {}])));
        assert!(!old_groups_are_usable(&json!([{"properties": []}])));
    }

    #[test]
    fn sees_tables_in_sql() {
        assert!(names_table(
            "select * from Stripe_Charges c",
            "stripe_charges"
        ));
        assert!(!names_table(
            "select stripe_charges_2 from x",
            "stripe_charges"
        ));
    }

    #[test]
    fn unwraps_queries() {
        let query = json!({"kind": "DataTableNode", "source": {"kind": "InsightVizNode",
            "source": {"kind": "TrendsQuery"}}});
        assert_eq!(unwrap(&query)["kind"], "TrendsQuery");
        assert!(unwrap(&json!(null))["kind"].is_null());
    }
}
