//! What the new instance does not have: other products with their data, things that
//! act on their own, and changes made to events at intake. Pages 08 and 10.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{Value, json};

use super::instance::COPIED;
use super::{CheckError, Ctx, Look, answer, look};
use crate::progress::Severity;
use crate::report::{Found, Section, bytes};
use crate::schema::ChTable;
use crate::source::{SourceError, ident};

/// Something with rows in the last this many days is in use.
const IN_USE_DAYS: i64 = 7;

pub struct Product {
    pub name: &'static str,
    /// Its events or rows are copied, and only the things in Postgres are not.
    is_copied: bool,
    /// Which ClickHouse tables hold its data.
    pub tables: fn(&str) -> bool,
    /// SQL condition on `event`, for the part in the events table.
    events: Option<&'static str>,
    /// Which Postgres tables hold its settings and its other rows.
    pub postgres: fn(&str) -> bool,
    left_behind: &'static str,
    /// The command that copies its rows, if `migrate copy` and the copy of events do not.
    command: Option<&'static str>,
}

/// A table that PostHog replaces by one with the next number, such as `logs34`.
pub fn numbered(name: &str, prefix: &str) -> bool {
    let rest = name.strip_prefix(prefix);
    rest.is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

pub const PRODUCTS: &[Product] = &[
    Product {
        name: "AI",
        is_copied: true,
        tables: |name| matches!(name, "sharded_ai_events" | "ai_events"),
        events: Some("startsWith(event, '$ai_')"),
        postgres: |name| {
            [
                "posthog_llm",
                "llm_analytics_",
                "ai_observability_",
                "ee_conversation",
                "ee_llm",
            ]
            .iter()
            .any(|start| name.starts_with(start))
        },
        left_behind: "its events are copied with the prompts and answers that the source still \
                      has, and so are managed prompts with their labels. Scores, data sets, \
                      evaluations and conversations with the assistant are not",
        command: None,
    },
    Product {
        name: "logs",
        is_copied: true,
        tables: |name| name == "logs" || numbered(name, "logs"),
        events: None,
        postgres: |name| name.starts_with("logs_"),
        left_behind: "rules for retention and metrics, signing secrets, and the history of alerts are \
                      not copied",
        command: Some("migrate copy --logs"),
    },
    Product {
        name: "traces",
        is_copied: true,
        tables: |name| name == "trace_spans" || numbered(name, "trace_spans"),
        events: None,
        postgres: |name| name.starts_with("tracing_"),
        left_behind: "rules for the retention of traces are not copied",
        command: Some("migrate copy --logs"),
    },
    Product {
        name: "metrics",
        is_copied: false,
        tables: |name| {
            let samples = name.strip_suffix("_samples");
            matches!(name, "metrics" | "metric_samples")
                || samples.is_some_and(|start| numbered(start, "metrics"))
                || numbered(name, "metrics")
                || numbered(name, "metric_samples")
        },
        events: None,
        postgres: |name| name.starts_with("metrics_"),
        left_behind: "nothing of it is copied",
        command: None,
    },
];

#[derive(Deserialize)]
struct Use {
    rows: i64,
    recent: i64,
    first: String,
    last: String,
    teams: Vec<i64>,
}

fn time_column(table: &ChTable) -> Option<&'static str> {
    ["observed_timestamp", "timestamp", "time_bucket"]
        .into_iter()
        .find(|name| table.has(name))
}

async fn usage(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &ChTable,
    condition: &str,
) -> Result<Option<Use>, CheckError> {
    let Some(time) = time_column(table) else {
        section.unanswered(&table.name, &"there is no column with a time");
        return Ok(None);
    };
    let sql = format!(
        "SELECT count() AS rows, countIf({time} > now() - INTERVAL {IN_USE_DAYS} DAY \
         AND {time} < now() + INTERVAL 1 DAY) AS recent, toString(min({time})) AS first, \
         toString(max({time})) AS last, arraySort(groupUniqArray(10000)(toInt64(team_id))) AS teams \
         FROM {} WHERE {condition}",
        table.path()
    );
    let row = ctx.ch(sql).one::<Use>().await;
    answer(section, &table.name, row)
}

pub async fn left_behind(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut settings_left: Vec<Vec<Value>> = Vec::new();
    for product in PRODUCTS {
        let (mut all, mut recent) = (0, 0);
        // Tables that this login does not see could be there.
        let mut known = ctx.schema.clickhouse.rights.database;
        let (mut users, mut leftover) = (BTreeSet::new(), Vec::new());
        let tables = ctx.schema.clickhouse.tables.iter();
        let tables = tables.filter(|table| {
            table.stores_rows() && (product.tables)(&table.name) && table.rows != Some(0)
        });
        let events = product
            .events
            .and_then(|condition| Some((ctx.schema.clickhouse.data("events")?, condition)));
        for (table, condition) in tables.map(|table| (table, "true")).chain(events) {
            let Some(found) = usage(ctx, section, table, condition).await? else {
                known = false;
                continue;
            };
            if found.rows == 0 {
                continue;
            }
            all += found.rows;
            recent += found.recent;
            users.extend(found.teams.iter().copied());
            let own = condition == "true";
            rows.push(vec![
                json!(product.name),
                json!(ctx.schema.clickhouse.label(table)),
                json!(found.rows),
                json!(own.then(|| bytes(table.bytes.unwrap_or(0)))),
                json!(found.first),
                json!(found.last),
                json!(found.teams),
                json!(if own {
                    expiry(ctx, section, table).await?
                } else {
                    None
                }),
            ]);
        }
        let mut objects = 0;
        let settings = ctx.schema.main.tables.iter();
        let settings = settings
            .filter(|(name, _)| (product.postgres)(name) && !COPIED.contains(&name.as_str()));
        for (table, _) in settings {
            let count = answer(section, table, ctx.count(table, "true").await)?;
            let Some(count) = count else {
                known = false;
                continue;
            };
            if count.rows > 0 {
                objects += count.rows;
                leftover.push(vec![json!(product.name), json!(table), count.into()]);
            }
        }
        if let Some(command) = product.command {
            if all > 0 {
                let reason = format!(
                    "is only copied with its own command: `{command}`. It brings what is not \
                     older than the new project keeps it, 14 days if not set otherwise"
                );
                let found = Found::about(all, &users);
                section.warn("products", product.name, &reason, found);
            }
            if objects > 0 {
                let tables = leftover.iter().map(|row| row[1].to_string());
                let found = Found::about(objects, tables);
                section.warn("products", product.name, product.left_behind, found);
            }
        } else if product.is_copied && objects == 0 {
            let reason = "has data, and all that it has here is copied";
            section.info("products", product.name, reason, Found::about(all, &users));
        } else if recent > 0 {
            let reason = format!(
                "is in use, and not all of it is copied: {}. Keep the old instance for the rest, or \
                 accept that it is lost",
                product.left_behind
            );
            // Accepting it is about these environments, not about each new row.
            section.block(
                "products",
                product.name,
                &reason,
                Found::about(recent, &users),
            );
        } else if all > 0 || objects > 0 {
            let reason = format!(
                "has data but none from the last {IN_USE_DAYS} days, and not all of it is copied: {}",
                product.left_behind
            );
            let tables = leftover.iter().map(|row| row[1].to_string());
            let about = users.iter().map(i64::to_string).chain(tables);
            let found = Found::about(all + objects, about);
            section.warn("products", product.name, &reason, found);
        }
        settings_left.extend(leftover);
        let state = match (recent, all + objects) {
            (0, 0) if !known => "not known",
            (0, 0) => "empty",
            (0, _) => "has old data",
            _ => "in use",
        };
        section.fact(product.name, state);
        section.skip(
            product.name,
            product.left_behind,
            if product.events.is_none() && product.command.is_none() {
                all
            } else {
                0
            },
        );
        section.skip(product.name, "rows in Postgres are not copied", objects);
    }
    let columns = [
        "product",
        "table",
        "rows",
        "size",
        "first",
        "last",
        "environments",
        "oldest expires",
    ];
    section.table("Other products", &columns, rows);
    let columns = ["product", "table", "rows"];
    section.table(
        "Rows of other products in Postgres",
        &columns,
        settings_left,
    );
    if ctx.schema.has("posthog_team", "heatmaps_opt_in") {
        let sql = "SELECT id::bigint FROM posthog_team WHERE heatmaps_opt_in ORDER BY id";
        let teams: Vec<(i64,)> = ctx.pg("posthog_team", sql).all().await?;
        let reason = "have heatmaps turned on. The new instance has none, and tells browsers not \
                      to send their data";
        let teams = Found::of(teams.into_iter().map(|(id,)| id));
        section.warn("teams", "heatmaps", reason, teams);
    }
    // Until crates/query uses them. The copy brings the values already.
    let web = [Look {
        table: "posthog_team",
        column: "modifiers",
        condition: "EXISTS (SELECT 1 FROM jsonb_each(CASE WHEN jsonb_typeof(modifiers) = 'object' \
                    THEN modifiers ELSE '{}' END) v WHERE v.key IN ('bounceRateDurationSeconds', \
                    'bounceRatePageViewMode', 'customBotDefinitions', 'cookielessTrafficIsRegular') \
                    AND v.value NOT IN ('null', 'false', '[]', '10', '\"count_pageviews\"'))",
        severity: Severity::Warning,
        entity: "teams",
        reason: "have their own rules for web analytics: when a visit counts as a bounce \
                 (bounceRateDurationSeconds, bounceRatePageViewMode) or what counts as a bot \
                 (customBotDefinitions, cookielessTrafficIsRegular). They are copied but not used \
                 yet, so bounce rates and visitors can differ",
    }];
    look(ctx, section, &web).await?;
    if let Some(table) = ctx.schema.clickhouse.data("heatmaps") {
        let rows = ctx.rows(section, table);
        section.warn(
            "products",
            "heatmaps",
            "clicks and scroll depth are not copied",
            rows,
        );
        section.skip("heatmaps", "the new instance has none", rows);
    }
    Ok(())
}

/// The day on which the oldest rows are deleted at the source.
async fn expiry(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &ChTable,
) -> Result<Option<String>, CheckError> {
    let columns = ["original_expiry_timestamp", "drop_date", "expiry_timestamp"];
    let Some(column) = columns.into_iter().find(|name| table.has(name)) else {
        return Ok(None);
    };
    #[derive(Deserialize)]
    struct Row {
        day: String,
    }
    let sql = format!(
        "SELECT toString(toDate(min({column}))) AS day FROM {}",
        table.path()
    );
    let row = answer(section, &table.name, ctx.ch(sql).one::<Row>().await)?;
    Ok(row.map(|row| row.day))
}

/// Postgres tables of things that the new instance does not have: table, condition
/// for a live row, name, and whether it acts on its own.
pub const OTHERS: &[(&str, &str, &str, bool)] = &[
    ("posthog_hogflow", "status = 'active'", "workflows", true),
    (
        "posthog_action",
        "NOT deleted AND post_to_slack",
        "actions that post to chat",
        true,
    ),
    ("posthog_pluginconfig", "enabled", "plugins", true),
    (
        "posthog_externaldatasource",
        "NOT coalesce(deleted, false)",
        "data warehouse sources",
        true,
    ),
    (
        "posthog_datawarehousesavedquery",
        "NOT coalesce(deleted, false)",
        "saved queries and views",
        false,
    ),
    ("posthog_notebook", "NOT deleted", "notebooks", false),
    (
        "posthog_comment",
        "NOT coalesce(deleted, false)",
        "comments",
        false,
    ),
    ("posthog_exportedasset", "true", "exported files", false),
    (
        "posthog_activitylog",
        "true",
        "entries in the activity log. Export it if you must keep an audit trail",
        false,
    ),
    ("posthog_changerequest", "true", "change requests", false),
    ("posthog_heatmapsaved", "true", "saved heatmaps", false),
    ("product_tours_producttour", "true", "product tours", false),
    (
        "posthog_webanalyticsfilterpreset",
        "true",
        "filters of web analytics",
        false,
    ),
    ("posthog_proxyrecord", "true", "managed proxies", false),
];

fn is_unknown_column(error: &SourceError) -> bool {
    matches!(error, SourceError::Refused { code, .. } if code == "42703")
}

pub async fn others(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let mut rows = Vec::new();
    for (table, live, what, acts) in OTHERS {
        let Some(shape) = ctx.schema.postgres(table) else {
            continue;
        };
        let changed = ["updated_at", "last_modified_at", "created_at"];
        let changed = changed.into_iter().find(|name| shape.has(name));
        let changed = changed.map_or("NULL::text".into(), |name| {
            format!("max({})::text", ident(name))
        });
        let sql = format!("SELECT count(*), {changed} FROM {table} WHERE {live}");
        let row: Result<(i64, Option<String>), _> = ctx.pg(table, sql).one().await;
        let row = match row {
            // Too many to count, or a version without one of the columns: all rows
            // instead, as an estimate if there is one.
            Err(error) if error.is_limit() || is_unknown_column(&error) => {
                let count = ctx.count(table, "true").await;
                count.map(|count| (count.rows, None, count.into()))
            }
            row => row.map(|(count, changed)| (count, changed, json!(count))),
        };
        let Some((count, changed, shown)) = answer(section, table, row)? else {
            continue;
        };
        if count == 0 {
            continue;
        }
        rows.push(vec![json!(what), shown, json!(changed)]);
        section.skip(table, "the new instance does not have them", count);
        if *acts {
            let reason = "run by themselves at the old instance and stop when it is turned off";
            section.warn("products", what, reason, count);
        } else {
            section.warn("products", what, "are not copied and are lost", count);
        }
    }
    let columns = ["what", "live rows", "last change"];
    section.table("Not in the new instance", &columns, rows);
    visible(ctx, section).await
}

/// What visitors of the apps would notice themselves, also if there is none of it: what, table,
/// columns that it needs, condition.
const VISIBLE: &[(&str, &str, &[&str], &str)] = &[
    (
        "active flags in version 2 (rules)",
        "posthog_featureflag",
        &["filters"],
        "active AND NOT coalesce(deleted, false) AND filters->>'version' = '2'",
    ),
    (
        RUNNING,
        "posthog_experiment",
        &["type"],
        "type = 'web' AND start_date IS NOT NULL AND end_date IS NULL AND NOT coalesce(deleted, false)",
    ),
    (
        "active site apps and site destinations",
        "posthog_hogfunction",
        &["type"],
        "type IN ('site_app', 'site_destination') AND enabled AND NOT deleted",
    ),
    (
        "active transformations",
        "posthog_hogfunction",
        &["type"],
        "type = 'transformation' AND enabled AND NOT deleted",
    ),
    (
        "active plugins",
        "posthog_pluginconfig",
        &["enabled"],
        "enabled",
    ),
    ("product tours", "product_tours_producttour", &[], "true"),
];

const RUNNING: &str = "running web experiments without code";

async fn visible(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let mut rows = Vec::new();
    for (what, table, columns, live) in VISIBLE {
        let is_there = ctx.has_table(table);
        if !is_there || !columns.iter().all(|column| ctx.schema.has(table, column)) {
            rows.push(vec![json!(what), json!(0)]);
            continue;
        }
        let sql = format!("SELECT count(*) FROM {table} WHERE {live}");
        let count: Result<(i64,), _> = ctx.pg(table, sql).one().await;
        let Some((count,)) = answer(section, what, count)? else {
            continue;
        };
        rows.push(vec![json!(what), json!(count)]);
        // The others have findings of their own.
        if *what == RUNNING {
            let reason = "are running and change pages without code. That stops with the switch: visitors \
                          see the page as it is. Build the variant into the page with the flag, or end them";
            section.warn("experiments", "web", reason, count);
        }
    }
    let columns = ["what", "number"];
    section.table("What visitors of your apps can notice", &columns, rows);
    Ok(())
}

/// Transformations that ship with PostHog and only add properties. All others can
/// rename an event, change its distinct id or remove the marker of the mirror.
const HARMLESS: &[&str] = &[
    "template-geoip",
    "template-user-agent",
    "plugin-posthog-plugin-geoip",
];

pub async fn transformations(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_hogfunction";
    if ctx.schema.has(TABLE, "type") {
        let template = if ctx.schema.has(TABLE, "template_id") {
            "template_id"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT id::text, team_id::bigint, {template}::text FROM {TABLE} \
             WHERE type = 'transformation' AND enabled AND NOT deleted ORDER BY team_id, id LIMIT 1000"
        );
        let rows: Vec<(String, i64, Option<String>)> = ctx.pg(TABLE, sql).all().await?;
        section.whole_list("active transformations", &rows, 1000);
        let custom = rows.iter().filter(|(_, _, template)| {
            !template
                .as_deref()
                .is_some_and(|name| HARMLESS.contains(&name))
        });
        let custom = Found::of(custom.map(|row| &row.0));
        let reason = "active transformations that can change events when they arrive. New events \
                      will look different here, and while mirroring an event can lose its marker \
                      and be copied twice. Turn them off or check what they do";
        section.warn("transformations", TABLE, reason, custom);
        let rows = rows.into_iter().map(|(id, team, template)| {
            vec![
                json!(id),
                json!(team),
                json!(template.unwrap_or_else(|| "own code".into())),
            ]
        });
        let columns = ["id", "environment", "template"];
        section.table("Active transformations", &columns, rows.collect());
    }
    const PLUGINS: &str = "posthog_pluginconfig";
    if ctx.schema.has(PLUGINS, "enabled") {
        let count = ctx.found(PLUGINS, "enabled").await?;
        let reason = "active plugins, which may change events when they arrive";
        section.warn("transformations", PLUGINS, reason, count);
    }
    let rejects = [Look {
        table: "posthog_eventdefinition",
        column: "enforcement_mode",
        condition: "enforcement_mode = 'reject'",
        severity: Severity::Warning,
        entity: "events",
        reason: "are refused by PostHog if a required property is missing or has another type. The \
                 new instance stores all of them. Correct what sends such events, or filter them \
                 out in insights",
    }];
    look(ctx, section, &rejects).await?;
    // 2.5, point 12.
    let setting = |name: &str| ctx.config.posthog_setting(name);
    let days = setting("HISTORICAL_REROUTING_THRESHOLD_DAYS")
        .unwrap_or("1")
        .to_owned();
    match setting("ENABLE_HISTORICAL_REROUTING")
        .map(str::to_lowercase)
        .as_deref()
    {
        Some("true" | "1" | "t" | "yes") => {
            let reason = "is on: late events take another way at the old instance. Mirrored events \
                          that waited too long lose their order, or are lost if nothing reads that topic";
            section.warn("mirror", "ENABLE_HISTORICAL_REROUTING", reason, 1);
            section.fact("days after which an event is late", days);
        }
        Some(_) => section.fact("ENABLE_HISTORICAL_REROUTING", "off"),
        None => {
            let reason =
                "not known. Look at the environment of the capture container; the default is off";
            section.info("mirror", "ENABLE_HISTORICAL_REROUTING", reason, 1);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn free_space(path: &std::path::Path) -> Option<u64> {
    let found = rustix::fs::statvfs(path).ok()?;
    Some(found.f_bavail * found.f_frsize)
}

#[cfg(not(unix))]
fn free_space(_path: &std::path::Path) -> Option<u64> {
    None
}

pub async fn volumes(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let rate = ctx.config.limits.bytes_per_second.max(1);
    let time = |size: u64| {
        let minutes = size / rate / 60;
        if minutes < 1 {
            "under a minute".to_owned()
        } else if minutes < 120 {
            format!("{minutes} min")
        } else {
            format!("{} h", minutes / 60)
        }
    };
    let mut postgres = 0;
    let mut tables: Vec<(&String, i64)> = Vec::new();
    for (name, table) in &ctx.schema.main.tables {
        tables.push((name, table.bytes));
    }
    if ctx.schema.persons_apart {
        let more = ctx.schema.persons.tables.iter();
        tables.extend(more.map(|(name, table)| (name, table.bytes)));
    }
    for (_, size) in &tables {
        postgres += u64::try_from(*size).unwrap_or(0);
    }
    let person = ctx.schema.postgres(&ctx.schema.person_table);
    let person = person.map_or(0, |table| u64::try_from(table.bytes).unwrap_or(0));
    let ids = ctx.schema.postgres("posthog_persondistinctid");
    let ids = ids.map_or(0, |table| u64::try_from(table.bytes).unwrap_or(0));
    let clickhouse = |name: &str| {
        let table = ctx.schema.clickhouse.data(name);
        table.and_then(|table| table.bytes).unwrap_or(0)
    };
    let events = clickhouse("events");
    #[derive(Deserialize)]
    struct Row {
        size: u64,
    }
    // They travel as text, so the speed limit counts them unpacked.
    let mut events_unpacked = None;
    if let Some(table) = ctx.schema.clickhouse.data("events") {
        let query = ctx
            .ch(
                "SELECT sum(data_uncompressed_bytes) AS size FROM system.parts WHERE active \
                 AND database = {database:String} AND table = {table:String}",
            )
            .param("database", &table.database)
            .param("table", &table.name);
        let row = answer(section, "unpacked size of events", query.one::<Row>().await)?;
        events_unpacked = row.map(|row| row.size);
    }
    let recordings = match ctx.schema.clickhouse.data("session_replay_events") {
        Some(index) if index.has("size") => {
            let sql = format!(
                "SELECT toUInt64(greatest(sum(size), 0)) AS size FROM {}",
                index.path()
            );
            let row = answer(
                section,
                "size of recordings",
                ctx.ch(sql).one::<Row>().await,
            )?;
            row.map(|row| row.size)
        }
        _ => None,
    };
    let mut rows = Vec::new();
    for (what, size) in [
        ("Postgres, all tables", Some(postgres)),
        ("persons and distinct ids", Some(person + ids)),
        ("events, unpacked", events_unpacked),
        ("recordings, as the index says", recordings),
    ] {
        rows.push(vec![
            json!(what),
            json!(size.map(bytes)),
            json!(size.map(time)),
        ]);
    }
    let title = format!("Time to copy at {} per second", bytes(rate));
    section.table(&title, &["what", "size", "time"], rows);
    // Texts of AI events come into the events here.
    let texts = clickhouse("ai_events");
    let is_log = |name: &str| {
        ["logs", "trace_spans"]
            .iter()
            .any(|prefix| name == *prefix || numbered(name, prefix))
    };
    let logs = ctx.schema.clickhouse.tables.iter();
    let logs = logs.filter(|table| table.stores_rows() && is_log(&table.name));
    let logs: u64 = logs.filter_map(|table| table.bytes).sum();
    let need = events + texts + logs + person + ids + recordings.unwrap_or(0);
    section.fact("events, compressed", bytes(events));
    section.fact("texts of AI events, compressed", bytes(texts));
    section.fact("logs and spans, compressed", bytes(logs));
    section.fact("disk space needed, about", bytes(need));
    let Some(target) = &ctx.config.target else {
        section.fact(
            "free disk space at the new instance",
            "not known, no target is configured",
        );
        return Ok(());
    };
    let recordings = recordings.unwrap_or(0);
    match free_space(&target.data_dir) {
        Some(free) => {
            section.fact("free disk space in DATA_DIR", bytes(free));
            // The copy keeps the parts of large recordings there for a moment.
            if free < recordings + recordings / 5 + (1 << 30) {
                let reason = "DATA_DIR has too little free disk space for the recordings and 1 GB \
                              more, which the copy of them needs while it runs. Make room or use a \
                              larger disk";
                section.block("volumes", "DATA_DIR", reason, 1);
            }
        }
        None => section.fact("free disk space in DATA_DIR", "not known, it is not here"),
    }
    let free = app_core::clickhouse::ClickHouse::new(target.clickhouse.clone());
    let free = match free {
        Ok(client) => {
            let sql = "SELECT sum(free_space) AS size FROM system.disks WHERE type = 'Local'";
            client.statement(sql).rows::<Row>().await.ok()
        }
        Err(_) => None,
    };
    let Some(free) = free.and_then(|mut rows| rows.pop()) else {
        section.unanswered(
            "free disk space at the new instance",
            &"its ClickHouse does not answer",
        );
        return Ok(());
    };
    section.fact("free disk space at the new instance", bytes(free.size));
    if free.size < need + need / 5 {
        let reason = "the new instance has too little free disk space, so the copy would stop in \
                      the middle. Make room or use a larger disk";
        section.block("volumes", "", reason, 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_products_by_their_tables() {
        let product = |table: &str| {
            PRODUCTS
                .iter()
                .find(|p| (p.tables)(table))
                .map(|product| product.name)
        };
        assert_eq!(product("logs34"), Some("logs"));
        assert_eq!(product("logs_attributes2"), None);
        assert_eq!(product("trace_spans"), Some("traces"));
        assert_eq!(product("metrics4_samples"), Some("metrics"));
        assert_eq!(product("sharded_ai_events"), Some("AI"));
        assert_eq!(product("events"), None);
    }
}
