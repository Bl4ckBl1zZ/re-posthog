//! Connections, versions, and how the schema differs from what we know.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use app_core::geoip::GeoIp as _;
use serde::Deserialize;
use serde_json::json;

use super::{CheckError, Ctx, answer};
use crate::report::Section;
use crate::schema::{Column, KNOWN, PERSON_TABLES, PostgresSchema, TypeChange, compare_type};
use crate::source::{ident, postgres::ReadOnlyPostgres};

/// Can we read everything, and does the server treat us as a reader?
pub async fn connections(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let mut databases = vec![&ctx.source.postgres];
    if ctx.source.has_own_persons_database() {
        databases.push(&ctx.source.persons);
    }
    for database in databases {
        postgres(section, database).await?;
    }
    let same = "the same database as the rest";
    let apart = "a database of their own";
    section.fact(
        "persons are in",
        if ctx.schema.persons_apart {
            apart
        } else {
            same
        },
    );
    persons_location(ctx, section).await?;

    #[derive(Deserialize)]
    struct Row {
        version: String,
        readonly: String,
        time: String,
    }
    let row: Row = ctx
        .ch(
            "SELECT version() AS version, toString(getSetting('readonly')) AS readonly, \
             toString(now('UTC')) AS time",
        )
        .one()
        .await?;
    section.fact("ClickHouse version", row.version);
    section.fact("ClickHouse clock (UTC)", row.time);
    if row.readonly == "0" {
        section.block("clickhouse", "", NOT_READ_ONLY, 1);
    }
    for (table, shards) in ctx.schema.clickhouse.split_over_shards() {
        let reason = "rows are spread over several servers; only one would be read, and the others \
                      lost. Bring them onto one server first";
        section.block(
            "clickhouse",
            &table,
            reason,
            i64::try_from(shards).unwrap_or(2),
        );
    }
    for what in ctx.source.gate.unknown() {
        let reason = "is not told by the source, so nothing pauses when it runs short. Watch the \
                      source while this runs";
        section.warn("clickhouse", what, reason, 1);
    }
    hidden_rows(ctx, section).await?;
    let rights = ctx.schema.clickhouse.rights;
    if rights.database && !rights.server {
        let reason = "this login does not see the other databases of the server. PostHog has all \
                      its tables in one, unless its settings name another one for logs";
        section.info("clickhouse", "other databases", reason, 1);
    }
    for name in [
        "CLICKHOUSE_LOGS_CLUSTER_HOST",
        "CLICKHOUSE_LOGS_CLUSTER_DATABASE",
    ] {
        // Compared with the usual values of the settings of PostHog itself.
        let main = match name {
            "CLICKHOUSE_LOGS_CLUSTER_HOST" => ctx.config.posthog_setting("CLICKHOUSE_HOST"),
            _ => Some(ctx.schema.clickhouse.database.as_str()),
        };
        let other = ctx.config.posthog_setting(name).filter(|value| {
            Some(*value) != main && !matches!(*value, "localhost" | "clickhouse" | "default")
        });
        let seen = name.ends_with("DATABASE") && rights.server;
        if other.is_some() && !seen {
            let problem = "the logs of the source are in another place, which is not looked at";
            section.unanswered(name, &problem);
        }
    }
    // Of the server that the copy goes to. PostHog has one built in.
    let own = ctx
        .config
        .target
        .as_ref()
        .and_then(|target| target.geoip_database.as_deref());
    if let Some(warning) = app_ingest::MaxMind::open(own).status().warning() {
        section.warn("places of addresses", "", &warning, 1);
    }
    if ctx.source.stores.is_empty() {
        let reason = "no object store is configured, so recordings and files are not checked";
        section.warn("object store", "", reason, 1);
    }
    for store in &ctx.source.stores {
        for bucket in store.buckets() {
            let name = format!("{}/{bucket}", store.name());
            match store.list(bucket, "", 1, Duration::from_secs(20)).await {
                Ok(listing) if listing.objects.is_empty() => {
                    section.fact(name, "reachable, empty");
                }
                Ok(_) => section.fact(name, "reachable"),
                Err(error) if error.is_fatal() => return Err(error.into()),
                Err(error) => section.unanswered(&name, &error),
            }
        }
    }
    Ok(())
}

async fn postgres(section: &mut Section, database: &ReadOnlyPostgres) -> Result<(), CheckError> {
    let (version, read_only, standby, name, can_write): (String, String, bool, String, bool) =
        database
            .query(
                "SELECT current_setting('server_version'), \
                 current_setting('transaction_read_only'), pg_is_in_recovery(), \
                 current_database()::text, coalesce((SELECT bool_or(\
                   has_table_privilege(c.oid, 'INSERT, UPDATE, DELETE')) FROM pg_class c \
                   JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.relkind IN ('r', 'p') \
                   AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
                   AND n.nspname NOT LIKE 'pg\\_%'), false)",
            )
            .one()
            .await?;
    section.fact(
        format!("{} version", database.name()),
        format!(
            "{version}, database {name}{}",
            if standby { ", standby" } else { "" }
        ),
    );
    if read_only != "on" {
        section.block("postgres", &name, NOT_READ_ONLY, 1);
    }
    let reason =
        "the login could write. This program never does, but a role with only SELECT is safer";
    section.info("postgres", &name, reason, i64::from(can_write));
    Ok(())
}

/// A row policy leaves rows out of every answer without an error. Postgres refuses such
/// queries, since they are sent with `row_security = off`.
async fn hidden_rows(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    #[derive(Deserialize)]
    struct Row {
        name: String,
    }
    // A policy for others can also hide all rows from a login that has none.
    let query = ctx
        .ch(
            "SELECT DISTINCT if(table = '', '*', table) AS name FROM system.row_policies \
             WHERE database IN ({database:String}, '') ORDER BY name",
        )
        .param("database", &ctx.schema.clickhouse.database);
    let rows = answer(section, "row policies", query.all::<Row>().await)?;
    for row in rows.into_iter().flatten() {
        let problem = "a row policy can hide rows of it from this login. Compare its number of \
                       rows with what an administrator sees";
        section.unanswered(&format!("rows of {}", row.name), &problem);
    }
    Ok(())
}

/// With two databases, both can have tables about persons. Only those of the persons
/// database are read.
async fn persons_location(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let table = &ctx.schema.person_table;
    if !ctx.source.has_own_persons_database() {
        return Ok(());
    }
    if !ctx.schema.persons_apart {
        let reason = "the persons database has no person table, so the main one is used. Check \
                      the address of the persons database, or leave it out";
        section.block("persons", table, reason, 1);
        return Ok(());
    }
    let (main, apart) = (&ctx.source.postgres, &ctx.source.persons);
    let names = PERSON_TABLES
        .iter()
        .copied()
        .filter(|name| *name != "_sqlx_migrations");
    let names: BTreeSet<&str> = names.chain([table.as_str()]).collect();
    for name in names {
        let holds_rows = |schema: &PostgresSchema| {
            let table = schema.tables.get(name);
            table.is_some_and(|table| matches!(table.relkind.as_str(), "r" | "p"))
        };
        if !holds_rows(&ctx.schema.main) {
            continue;
        }
        let any = format!("SELECT EXISTS (SELECT 1 FROM {})", ident(name));
        let here = main.query(&any).scalar::<bool>().await;
        if answer(section, &format!("{name} in the main database"), here)? != Some(true) {
            continue;
        }
        if !ctx.schema.persons.tables.contains_key(name) {
            let reason = "has rows in the main database, and the persons database has no such \
                          table. Persons are read from there only, so these rows would be lost. \
                          The source is moved in part: finish that first";
            section.block("persons", name, reason, 1);
            continue;
        }
        let there = apart.query(&any).scalar::<bool>().await;
        let question = format!("{name} in the persons database");
        match answer(section, &question, there)? {
            Some(true) if name == table => newest_person(ctx, section, name).await?,
            Some(true) => compare_rows(ctx, section, name).await?,
            Some(false) => {
                let reason = "has rows in the main database, and is empty in the persons \
                              database. Persons are read from there only, so these rows would be \
                              lost. The source is moved in part: finish that first";
                section.block("persons", name, reason, 1);
            }
            None => {}
        }
    }
    Ok(())
}

/// Fewer rows where we read than in the copy that was left behind.
async fn compare_rows(ctx: &Ctx<'_>, section: &mut Section, table: &str) -> Result<(), CheckError> {
    let sql = format!("SELECT count(*) FROM {}", ident(table));
    let mut counts = Vec::new();
    for database in [&ctx.source.postgres, &ctx.source.persons] {
        let query = database.query(&sql).time(ctx.config.limits.count_time);
        let question = format!("rows of {table} in both databases");
        let Some(count) = answer(section, &question, query.scalar::<i64>().await)? else {
            return Ok(());
        };
        counts.push(count);
    }
    if counts[0] > counts[1] {
        let reason = "has more rows in the main database than in the persons database, which is \
                      the one that is read";
        section.warn("persons", table, reason, counts[0] - counts[1]);
    } else {
        let reason = "the main database has an old copy, which is not read";
        section.info("persons", table, reason, counts[0]);
    }
    Ok(())
}

async fn newest_person(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &str,
) -> Result<(), CheckError> {
    let sql = format!(
        "SELECT max(id)::bigint, max(created_at)::text FROM (SELECT id, created_at FROM {} \
         ORDER BY id DESC LIMIT 1000) t",
        ident(table)
    );
    type Newest = (Option<i64>, Option<String>);
    let main: Newest = ctx.source.postgres.query(&sql).one().await?;
    let apart: Newest = ctx.source.persons.query(&sql).one().await?;
    section.fact("newest person in the main database", main.1.clone());
    section.fact("newest person in the persons database", apart.1.clone());
    // Postgres prints times in one zone, so the text can be compared.
    if apart.0 <= main.0 || apart.1 <= main.1 {
        let reason = "both databases have persons, and the main one does not look older. \
                      Find out which is in use. If it is the main one, leave out the address of the \
                      persons database, otherwise accept it";
        section.block("persons", table, reason, 1);
    } else {
        let reason = "the main database has an old copy of the persons, which is not read";
        section.info("persons", table, reason, 1);
    }
    Ok(())
}

const NOT_READ_ONLY: &str = "the session is not read-only, so nothing keeps this program from \
                             writing to the source. Use a login that can only read";

/// Tables that are copied. A column that we do not know is only looked at here.
pub const COPIED: &[&str] = &[
    "posthog_organization",
    "posthog_project",
    "posthog_team",
    "posthog_user",
    "posthog_organizationmembership",
    "posthog_organizationinvite",
    "posthog_personalapikey",
    "posthog_projectsecretapikey",
    "posthog_webauthncredential",
    "posthog_person",
    "posthog_persondistinctid",
    "posthog_personlessdistinctid",
    "posthog_group",
    "posthog_grouptypemapping",
    "posthog_cohort",
    "posthog_cohortpeople",
    "posthog_featureflag",
    "posthog_featureflaghashkeyoverride",
    "posthog_scheduledchange",
    "posthog_dashboard",
    "posthog_dashboarditem",
    "posthog_dashboardtile",
    "posthog_text",
    "posthog_buttontile",
    "posthog_dashboardwidget",
    "posthog_datacolortheme",
    "posthog_quickfilter",
    "posthog_quickfiltercontext",
    "posthog_insightvariable",
    "posthog_sharingconfiguration",
    "posthog_sharepassword",
    "posthog_annotation",
    "posthog_action",
    "posthog_actionstep",
    "posthog_tag",
    "posthog_taggeditem",
    "posthog_eventdefinition",
    "posthog_propertydefinition",
    "posthog_uploadedmedia",
    "posthog_sessionrecording",
    "posthog_sessionrecordingplaylist",
    "posthog_sessionrecordingplaylistitem",
    "posthog_asyncdeletion",
    "posthog_evaluationcontext",
    "posthog_featureflagevaluationcontext",
    "event_definitions_eventdefinitionmetadata",
    "event_definitions_propertydefinitionmetadata",
    "posthog_alertconfiguration",
    "posthog_alertsubscription",
    "posthog_threshold",
    "posthog_subscription",
    "posthog_subscription_dashboard_export_insights",
    "posthog_hogfunction",
    "posthog_batchexport",
    "posthog_batchexportdestination",
    "posthog_earlyaccessfeature",
    "posthog_llmprompt",
    "posthog_llmpromptlabel",
    "logs_logsalertconfiguration",
    "logs_logsview",
    "logs_logsexclusionrule",
    "logs_teamlogsconfig",
    "tracing_tracingview",
    "tracing_teamtracingconfig",
    // Read again from the text of the prompt.
    "posthog_llmpromptdependency",
    "posthog_survey",
    "posthog_survey_actions",
    "posthog_surveyresponsearchive",
    "posthog_experiment",
    "posthog_experimentholdout",
    "posthog_experimentsavedmetric",
    "posthog_experimenttosavedmetric",
    "posthog_errortrackingissue",
    "posthog_errortrackingstackframe",
    "posthog_errortrackingseverityrule",
    "posthog_errortrackingissuetag",
    "posthog_errortrackingissuetagrule",
    "posthog_errortrackingissuefingerprintv2",
    "posthog_errortrackingissueassignment",
    "posthog_errortrackinggroupingrule",
    "posthog_errortrackingsuppressionrule",
    "posthog_errortrackingassignmentrule",
    "posthog_errortrackingrelease",
    "posthog_errortrackingsymbolset",
];

/// Without these the source is too old or not a PostHog. 2.4.
const NEEDED: &[(&str, &[&str])] = &[
    ("posthog_organization", &["id", "name"]),
    (
        "posthog_team",
        &[
            "id",
            "uuid",
            "organization_id",
            "api_token",
            "name",
            "timezone",
        ],
    ),
    (
        "posthog_user",
        &["id", "uuid", "email", "password", "is_active"],
    ),
    (
        "posthog_organizationmembership",
        &["organization_id", "user_id", "level"],
    ),
    (
        "posthog_person",
        &[
            "id",
            "uuid",
            "team_id",
            "created_at",
            "properties",
            "is_identified",
            "version",
        ],
    ),
    (
        "posthog_persondistinctid",
        &["distinct_id", "person_id", "team_id"],
    ),
    ("posthog_cohort", &["id", "team_id", "filters", "is_static"]),
    (
        "posthog_featureflag",
        &["id", "team_id", "key", "filters", "active"],
    ),
    ("posthog_dashboard", &["id", "team_id", "filters"]),
    (
        "posthog_dashboarditem",
        &["id", "team_id", "short_id", "filters", "query"],
    ),
    (
        "posthog_dashboardtile",
        &["id", "dashboard_id", "insight_id", "layouts"],
    ),
];

/// Newer things that an older source lacks. What we read instead.
const OLDER_FORMS: &[(&str, &str, &str)] = &[
    (
        "posthog_project",
        "id",
        "no projects: each environment becomes its own project",
    ),
    (
        "posthog_team",
        "parent_team_id",
        "no environments below a project",
    ),
    (
        "posthog_personalapikey",
        "secure_value",
        "API keys are stored in plain text and are hashed while copying",
    ),
    (
        "posthog_personalapikey",
        "scopes",
        "API keys have no scopes: all have full access",
    ),
    (
        "posthog_action",
        "steps_json",
        "steps of actions are read from posthog_actionstep",
    ),
    (
        "posthog_personlessdistinctid",
        "distinct_id",
        "no events without persons",
    ),
    (
        "posthog_grouptypemapping",
        "project_id",
        "group types belong to environments",
    ),
    ("posthog_group", "group_key", "no groups"),
    (
        "posthog_featureflaghashkeyoverride",
        "hash_key",
        "no flag values kept over a login",
    ),
    (
        "posthog_featureflag",
        "evaluation_runtime",
        "flags are evaluated everywhere",
    ),
    (
        "posthog_featureflag",
        "bucketing_identifier",
        "flags use the distinct id",
    ),
    (
        "posthog_person",
        "is_deleted",
        "deleted persons leave no trace in Postgres",
    ),
];

/// A person table with another name has the columns of the usual one.
fn known_name<'a>(ctx: &'a Ctx<'_>, table: &'a str) -> &'a str {
    if table == ctx.schema.person_table {
        "posthog_person"
    } else {
        table
    }
}

pub async fn shape(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let real = |name: &'static str| {
        if name == "posthog_person" {
            ctx.schema.person_table.clone()
        } else {
            name.to_owned()
        }
    };
    let too_old = "is needed and missing. The source is too old or changed: upgrade it first";
    for (name, columns) in NEEDED {
        let name = real(name);
        let Some(table) = ctx.schema.postgres(&name) else {
            section.block("schema", &name, too_old, 1);
            continue;
        };
        for column in columns.iter().filter(|column| !table.has(column)) {
            section.block("schema", &format!("{name}.{column}"), too_old, 1);
        }
    }
    for (table, column, instead) in OLDER_FORMS {
        if !ctx.schema.has(&real(table), column) {
            section.info("schema", &format!("{table}.{column}"), instead, 1);
        }
    }
    let mut missing = Vec::new();
    for name in COPIED {
        let name = real(name);
        let Some(table) = ctx.schema.postgres(&name) else {
            missing.push(name);
            continue;
        };
        let Some(known) = KNOWN.get(known_name(ctx, &name)) else {
            continue;
        };
        for (column, shape) in &table.columns {
            if let Some(expected) = known.columns.get(column)
                && compare_type(&expected.kind, &shape.kind) == TypeChange::Different
            {
                let item = format!("{name}.{column}");
                let reason = "has another type than we know";
                section.fact(format!("type of {item}"), shape.kind.clone());
                if table.primary_key.contains(column) || column.ends_with("id") {
                    let reason = "has another type than we know, so rows could be lost or mixed \
                                  up. Upgrade the source first, or change it back";
                    section.block("schema", &item, reason, 1);
                } else {
                    section.warn("schema", &item, reason, 1);
                }
            }
        }
        let unknown = table.columns.iter().filter(|(column, _)| {
            !known.columns.contains_key(*column) && !known.removed.contains_key(*column)
        });
        let mut unknown: BTreeMap<&String, &Column> = unknown.collect();
        // Newer than our map. PostHog sets it with each event of a person.
        let seen = "last_seen_at".to_owned();
        if name == ctx.schema.person_table && unknown.remove(&seen).is_some() {
            let reason = "is not copied: when a person was seen last. The events are copied, and \
                          say the same";
            section.info("schema", &format!("{name}.{seen}"), reason, 1);
        }
        if !unknown.is_empty() {
            let result = unknown_columns(ctx, section, &name, &unknown).await;
            answer(section, &format!("unknown columns of {name}"), result)?;
        }
    }
    if !missing.is_empty() {
        section.fact("tables the source does not have", missing);
    }
    super::assigned::postgres(ctx, section).await?;
    clickhouse_shape(ctx, section).await?;
    migrations(ctx, section).await
}

/// Counts rows where a column that we do not copy holds something.
async fn unknown_columns(
    ctx: &Ctx<'_>,
    section: &mut Section,
    table: &str,
    columns: &BTreeMap<&String, &Column>,
) -> Result<(), CheckError> {
    let counts = columns.keys().enumerate().map(|(n, column)| {
        let column = ident(column);
        let n = n + 1;
        format!(
            "count(*) FILTER (WHERE {column} IS NOT NULL AND {column}::text IS DISTINCT FROM ${n} \
             AND {column}::text NOT IN ('', '{{}}', '[]'))"
        )
    });
    let sql = format!(
        "SELECT ARRAY[{}]::bigint[] FROM {}",
        counts.collect::<Vec<_>>().join(", "),
        ident(table)
    );
    let mut query = ctx.pg(table, sql);
    for column in columns.values() {
        query = query.bind(column.default.as_deref().and_then(literal));
    }
    let counts: Option<Vec<i64>> = match query.scalar().await {
        Ok(counts) => Some(counts),
        Err(error) if error.is_limit() => None,
        Err(error) => return Err(error.into()),
    };
    for (n, (column, shape)) in columns.iter().enumerate() {
        let item = format!("{table}.{column}");
        section.fact(format!("unknown column {item}"), shape.kind.clone());
        match counts.as_ref().and_then(|counts| counts.get(n)) {
            Some(0) => {}
            Some(&count) => {
                section.warn(
                    "schema",
                    &item,
                    "unknown column with data that is not copied",
                    count,
                );
            }
            None => {
                let problem = "unknown column; the table is too large to look for data in it";
                section.unanswered(&item, &problem);
            }
        }
    }
    Ok(())
}

/// The value of a constant default, as text. `'x'::text` gives `x`.
fn literal(default: &str) -> Option<String> {
    if let Some(rest) = default.strip_prefix('\'') {
        let end = rest.rfind('\'')?;
        let tail = &rest[end + 1..];
        let plain = tail.is_empty() || tail.starts_with("::");
        return plain.then(|| rest[..end].replace("''", "'"));
    }
    let number = default.trim_matches(['(', ')']).parse::<f64>().is_ok();
    (number || matches!(default, "true" | "false"))
        .then(|| default.trim_matches(['(', ')']).to_owned())
}

/// Columns of `events` that are copied or known to be useless. 3.2.
const EVENT_COLUMNS: &[&str] = &[
    "uuid",
    "event",
    "properties",
    "timestamp",
    "team_id",
    "distinct_id",
    "elements_chain",
    "created_at",
    "person_id",
    "person_created_at",
    "person_properties",
    "person_mode",
    "historical_migration",
    "_timestamp",
    "_offset",
    "inserted_at",
    "is_deleted",
    "group0_properties",
    "group1_properties",
    "group2_properties",
    "group3_properties",
    "group4_properties",
    "group0_created_at",
    "group1_created_at",
    "group2_created_at",
    "group3_created_at",
    "group4_created_at",
    "consumer_breadcrumbs",
    "_partition",
    "_topic",
    // Made from elements_chain.
    "elements_chain_href",
    "elements_chain_texts",
    "elements_chain_ids",
    "elements_chain_elements",
];

const NEEDED_EVENT_COLUMNS: &[&str] = &[
    "uuid",
    "event",
    "properties",
    "timestamp",
    "team_id",
    "distinct_id",
    "elements_chain",
    "created_at",
    "person_id",
    "person_properties",
    "_timestamp",
];

/// What pages of events are read in order of.
pub const EVENT_KEY: &str =
    "team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)";

async fn clickhouse_shape(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let Some(events) = ctx.schema.clickhouse.data("events") else {
        section.block("schema", "clickhouse events", super::events::NO_EVENTS, 1);
        return Ok(());
    };
    section.fact("events are read from", events.name.clone());
    section.fact("engine", events.engine.clone());
    section.fact("sort key", events.sorting_key.clone());
    for column in NEEDED_EVENT_COLUMNS {
        if !events.has(column) {
            let reason =
                "is needed and missing. The source is too old or changed: upgrade it first";
            section.block("schema", &format!("{}.{column}", events.name), reason, 1);
        }
    }
    if events.sorting_key != EVENT_KEY || !events.engine.contains("Replacing") {
        let reason = "events have another key or engine than we know, so some could be lost or doubled. \
             Upgrade the source first";
        section.block("schema", &events.name, reason, 1);
    }
    let unknown = events.columns.iter().filter(|(name, column)| {
        !EVENT_COLUMNS.contains(&name.as_str())
            && !column.is_materialised()
            // Slots of PostHog, filled from properties.
            && !name.starts_with("dmat_")
            && !name.starts_with("mat_")
            && !name.starts_with('$')
    });
    for (name, column) in unknown {
        #[derive(Deserialize)]
        struct Row {
            count: i64,
        }
        let item = format!("{}.{name}", events.name);
        section.fact(format!("unknown column {item}"), column.kind.clone());
        let name = ident(name);
        let sql = format!(
            "SELECT count() AS count FROM {} WHERE isNotNull({name}) \
             AND {name} != defaultValueOfArgumentType({name})",
            events.path()
        );
        let count = answer(section, &item, ctx.ch(sql).one::<Row>().await)?;
        let reason = "unknown column with data that is not copied";
        section.warn("schema", &item, reason, count.map_or(0, |row| row.count));
    }
    let materialised = events.columns.values().filter(|c| c.is_materialised());
    section.fact("materialised columns, not copied", materialised.count());
    super::assigned::clickhouse(ctx, section);
    Ok(())
}

/// Only a hint for the reader: nothing is decided by it.
async fn migrations(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let number = |name: &str| -> Option<u32> { name.get(..4)?.parse().ok() };
    if ctx.has_table("django_migrations") {
        let names: Vec<(String, String)> = ctx
            .pg(
                "django_migrations",
                "SELECT app::text, name::text FROM django_migrations ORDER BY id DESC LIMIT 5000",
            )
            .all()
            .await?;
        section.fact("Django migrations", names.len());
        let newest = names
            .iter()
            .take(3)
            .map(|(app, name)| format!("{app}.{name}"));
        section.fact("newest Django migrations", newest.collect::<Vec<_>>());
        let columns = KNOWN.values().flat_map(|table| table.columns.values());
        let known = columns.filter_map(|column| number(&column.since)).max();
        let newer = names
            .iter()
            .filter(|(app, name)| app == "posthog" && number(name) > known)
            .count();
        let reason = "migrations with a higher number than we know: a newer version or a fork";
        let newer = i64::try_from(newer).unwrap_or(i64::MAX);
        section.info("schema", "django_migrations", reason, newer);
    }
    if ctx.has_table("posthog_asyncmigration") {
        let rows: Vec<(String, i32, i32)> = ctx
            .pg(
                "posthog_asyncmigration",
                "SELECT name::text, status::int, coalesce(progress, 0)::int \
                 FROM posthog_asyncmigration ORDER BY id LIMIT 100",
            )
            .all()
            .await?;
        section.whole_list("async migrations", &rows, 100);
        for (name, status, _) in &rows {
            if *status != 2 {
                let reason =
                    "this async migration does not look finished; events can be half rewritten";
                section.warn("schema", name, reason, 1);
            }
        }
        let rows = rows
            .into_iter()
            .map(|(name, status, progress)| vec![json!(name), json!(status), json!(progress)]);
        let columns = ["name", "status (2 is done)", "progress"];
        section.table("Async migrations", &columns, rows.collect());
    }
    let table = "infi_clickhouse_orm_migrations";
    let database = &ctx.schema.clickhouse.database;
    if let Some(table) = ctx.schema.clickhouse.table(database, table) {
        #[derive(Deserialize)]
        struct Row {
            name: String,
        }
        let sql = format!(
            "SELECT DISTINCT module_name AS name FROM {} ORDER BY name DESC LIMIT 3",
            table.path()
        );
        let names = ctx.ch(sql).all::<Row>().await;
        if let Some(names) = answer(section, "ClickHouse migrations", names)? {
            let names: Vec<String> = names.into_iter().map(|row| row.name).collect();
            section.fact("newest ClickHouse migrations", names);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_constant_defaults() {
        assert_eq!(literal("'it''s'::text").as_deref(), Some("it's"));
        assert_eq!(literal("false").as_deref(), Some("false"));
        assert_eq!(literal("(-1)").as_deref(), Some("-1"));
        assert_eq!(literal("nextval('x'::regclass)"), None);
        assert_eq!(literal("now()"), None);
    }

    #[test]
    fn every_needed_table_is_in_the_map() {
        for (table, columns) in NEEDED {
            for column in *columns {
                assert!(
                    KNOWN[*table].columns.contains_key(*column),
                    "{table}.{column}"
                );
            }
        }
        for table in COPIED {
            assert!(KNOWN.contains_key(*table), "{table}");
        }
    }
}
