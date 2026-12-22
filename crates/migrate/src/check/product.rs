//! Insights, dashboards, cohorts, flags and actions: which forms are in use, and
//! which of them the new instance does not know. See page 06.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use sqlx::Row as _;

use super::accounts::ids;
use super::{CheckError, Ctx};
use crate::report::Section;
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
    let warehouse = warehouse_tables(ctx).await?;

    let columns = ["id", "filters", "query", "saved", "deleted"];
    let old_link = ctx.schema.has(TABLE, "dashboard_id");
    let mut columns = columns.to_vec();
    if old_link {
        columns.push("dashboard_id");
    }
    let pages = Keyset::new(TABLE, &columns, &[("id", "bigint")], 500);
    let mut after = None;
    let (mut live, mut deleted, mut history, mut both, mut empty) = (0, 0, 0, 0, Vec::new());
    let mut kinds = Tally::default();
    let mut unsupported = Tally::default();
    let mut legacy = Tally::default();
    let mut newer = Tally::default();
    let mut operators = Tally::default();
    let mut types = Tally::default();
    let mut warehouse_users = BTreeSet::new();
    let mut other_databases = BTreeSet::new();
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
            let query: Option<Value> = row.try_get("query").unwrap_or_default();
            let query = query.unwrap_or_default();
            let old: Option<Value> = row.try_get("filters").unwrap_or_default();
            let old = old.unwrap_or_default();
            let has_old = old.get("insight").is_some()
                || old.get("events").is_some()
                || old.get("actions").is_some();
            let Some(kind) = unwrap(&query)["kind"].as_str() else {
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
            both += i64::from(has_old);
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
    section.skip("insights", "deleted at the source", deleted);
    section.skip(
        "insights",
        "never saved and on no dashboard (old history)",
        history,
    );
    let columns = ["kind", "insights", "ids"];
    for (kind, list) in &unsupported.0 {
        let reason = "insights of a kind that the new instance does not show yet. They are kept";
        section.warn("insights", kind, reason, many(list.len()));
    }
    for (kind, list) in &newer.0 {
        let reason = "insights in a newer version of the query format than we know";
        section.block("insights", kind, reason, many(list.len()));
    }
    for (kind, list) in &legacy.0 {
        let reason = "insights only in the old filter format. They are converted, and may be blank \
                      at the source";
        if matches!(kind.as_str(), "TRENDS" | "FUNNELS" | "RETENTION" | "PATHS") {
            section.info("insights", kind, reason, many(list.len()));
        } else {
            let reason = "insights only in the old filter format, of a kind that is not shown yet";
            section.warn("insights", kind, reason, many(list.len()));
        }
    }
    section.info(
        "insights",
        "",
        "insights in both formats. The new one is used",
        both,
    );
    if !empty.is_empty() {
        let reason = "insights without any query. They are copied empty";
        section.warn("insights", &ids(&empty), reason, many(empty.len()));
    }
    let reason = "insights that read data warehouse tables, which the new instance does not have. \
                  They will fail";
    section.warn(
        "insights",
        &ids(&warehouse_users),
        reason,
        many(warehouse_users.len()),
    );
    let reason = "insights that query another database. They will fail";
    section.warn(
        "insights",
        &ids(&other_databases),
        reason,
        many(other_databases.len()),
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
    dashboards(ctx, section).await
}

fn many(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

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
        section.warn(entity, value, &reason, many(list.len()));
    }
}

/// Names of tables that only the data warehouse has.
async fn warehouse_tables(ctx: &Ctx<'_>) -> Result<Vec<String>, CheckError> {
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
            let sql = format!("SELECT DISTINCT name::text FROM {table} WHERE {live} LIMIT 5000");
            let rows: Vec<(String,)> = ctx.pg(table, sql).all().await?;
            names.extend(rows.into_iter().map(|row| row.0));
        }
    }
    Ok(names)
}

async fn dashboards(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let live = ctx
        .count("posthog_dashboard", "NOT coalesce(deleted, false)")
        .await?;
    let deleted = ctx.count("posthog_dashboard", "deleted").await?;
    section.fact("dashboards", live);
    section.skip("dashboards", "deleted at the source", deleted.rows);
    const TILES: &str = "posthog_dashboardtile";
    let gone = ctx.count(TILES, "deleted").await?;
    section.skip("dashboard tiles", "deleted at the source", gone.rows);
    for (column, what) in [("widget_id", "widgets"), ("button_tile_id", "buttons")] {
        if ctx.schema.has(TILES, column) {
            let condition = format!("{column} IS NOT NULL AND NOT coalesce(deleted, false)");
            let count = ctx.count(TILES, &condition).await?.rows;
            let reason = "dashboard tiles of a kind that the new instance does not have";
            section.warn("dashboards", what, reason, count);
            section.skip("dashboard tiles", what, count);
        }
    }
    if ctx.schema.has("posthog_dashboard", "is_shared") {
        let count = ctx
            .count("posthog_dashboard", "is_shared AND share_token IS NOT NULL")
            .await?;
        section.warn(
            "dashboards",
            "",
            "dashboards shared in the oldest way",
            count.rows,
        );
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
            let count = ctx.count(LINKS, &other).await?.rows;
            let reason =
                "public links to things that the new instance does not have. They stop working";
            section.warn("dashboards", LINKS, reason, count);
        }
    }
    Ok(())
}

type Flag = (i64, Value, Option<i64>, bool, String, String, bool);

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
        "SELECT id::bigint, coalesce(filters, 'null'), {}::bigint, active, \
         coalesce({}::text, 'all'), coalesce({}::text, 'distinct_id'), coalesce({}, false) \
         FROM {TABLE} WHERE {live} ORDER BY id LIMIT 20000",
        has("rollout_percentage", "NULL"),
        has("evaluation_runtime", "'all'"),
        has("bucketing_identifier", "'distinct_id'"),
        has("ensure_experience_continuity", "false"),
    );
    let flags: Vec<Flag> = ctx.pg(TABLE, sql).all().await?;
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
            "flags in format 2, which the new instance does not know",
        ),
        (FORM_ODD, true, "flags whose filters have an unknown form"),
        (
            FORM_COLUMN,
            false,
            "flags in the oldest form, with only a percentage in a column. Check their values after the copy",
        ),
    ] {
        if let Some(list) = forms.0.get(form) {
            if severity_is_stop {
                section.block("flags", &ids(list), reason, many(list.len()));
            } else {
                section.warn("flags", &ids(list), reason, many(list.len()));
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
                      another value";
        section.block(
            "flags",
            &format!("{what}: {}", ids(list)),
            reason,
            many(list.len()),
        );
    }
    forms.table(section, "Forms of flags", ["form", "flags", "ids"]);
    operators.table(section, "Operators in flags", ["operator", "flags", "ids"]);
    if ctx.has_table("posthog_scheduledchange") {
        let waiting = "executed_at IS NULL";
        let count = ctx.count("posthog_scheduledchange", waiting).await?.rows;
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
                    let id = &map.get("value").cloned().unwrap_or_default();
                    let id = id.as_i64().or_else(|| id.as_str()?.parse().ok());
                    refers.extend(id);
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

pub async fn cohorts(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_cohort";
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
        "SELECT id::bigint, coalesce(filters, 'null'), coalesce({}, 'null'), \
         coalesce({}, 'null'), is_static, coalesce({}, 0)::bigint FROM {TABLE} \
         WHERE NOT coalesce(deleted, false) ORDER BY id LIMIT 20000",
        has("groups", "NULL::jsonb"),
        has("query", "NULL::jsonb"),
        has("errors_calculating", "0"),
    );
    type Cohort = (i64, Value, Value, Value, bool, i64);
    let cohorts: Vec<Cohort> = ctx.pg(TABLE, sql).all().await?;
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
        let reason = "cohorts with a condition that the new instance does not know";
        section.block(
            "cohorts",
            &format!("{kind}: {}", ids(list)),
            reason,
            many(list.len()),
        );
    }
    if !hopeless.is_empty() {
        let reason = "cohorts in the oldest form with a group that means nothing. They cannot be \
                      converted, and flags that use them would change: repair or delete them";
        section.block("cohorts", &ids(&hopeless), reason, many(hopeless.len()));
    }
    if let Some(list) = forms.0.get("SQL") {
        let reason = "cohorts made with SQL. They work only if the new instance can run that SQL";
        section.warn("cohorts", &ids(list), reason, many(list.len()));
    }
    let circle = cycles(&refers);
    if !circle.is_empty() {
        let reason = "cohorts that refer to themselves";
        section.warn("cohorts", &ids(&circle), reason, many(circle.len()));
    }
    if !failing.is_empty() {
        let reason = "cohorts whose calculation fails at the source. Their members there are old, \
                      so counts will differ";
        section.info("cohorts", &ids(&failing), reason, many(failing.len()));
    }
    forms.table(section, "Forms of cohorts", ["form", "cohorts", "ids"]);
    kinds.table(
        section,
        "Conditions of cohorts",
        ["condition", "cohorts", "ids"],
    );

    if ctx.schema.has("posthog_action", "steps_json") {
        section.fact(
            "actions",
            ctx.count("posthog_action", "NOT coalesce(deleted, false)")
                .await?,
        );
        let old = "steps_json IS NULL AND NOT coalesce(deleted, false)";
        let old = ctx.count("posthog_action", old).await?.rows;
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
