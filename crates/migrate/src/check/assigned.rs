//! Which check looks at which table. Every table of the source that holds rows is either
//! copied, looked at by a check, or named here as left behind.

use serde_json::{Value, json};

use super::instance::COPIED;
use super::products::{OTHERS, PRODUCTS, numbered};
use super::{CheckError, Ctx, answer, ordinary};
use crate::report::{Found, Section};
use crate::source::{SourceError, ident};

/// Read by the check with this id, which says what happens to the rows.
const CHECKED: &[(&str, &str)] = &[
    ("posthog_organizationdomain", "sign-in"),
    ("social_auth_usersocialauth", "sign-in"),
    ("otp_totp_totpdevice", "sign-in"),
    ("access_control_propertyaccesscontrol", "access"),
    ("ee_accesscontrol", "access"),
    ("ee_role", "access"),
    ("ee_rolemembership", "access"),
    ("ee_explicitteammembership", "access"),
    ("ee_dashboardprivilege", "access"),
    ("ee_featureflagroleaccess", "access"),
    ("ee_organizationresourceaccess", "access"),
    ("posthog_instancesetting", "projects"),
    ("posthog_personoverride", "persons"),
    ("posthog_flatpersonoverride", "persons"),
    ("posthog_pendingpersonoverride", "persons"),
    ("lifecycle_op", "persons"),
    ("person_publish_outbox", "persons"),
    ("person_tombstone_publish_queue", "persons"),
    ("person_pg_cleanup_queue", "persons"),
    ("posthog_datadeletionrequest", "deletes"),
    ("posthog_featureflagoverride", "flags"),
    ("posthog_sessionrecordingevent", "recordings"),
    ("posthog_asyncmigration", "schema"),
    ("django_migrations", "schema"),
];

/// Mapped tables that nothing copies: what is lost with them.
const LEFT: &[(&str, &str)] = &[
    (
        "posthog_identityproviderconfig",
        "settings of single sign-on. Set it up again at the new instance",
    ),
    (
        "access_control_teamaccesscontrolconfig",
        "settings for access rules of environments. The new instance has no such rules",
    ),
    (
        "posthog_revokedteamsecrettoken",
        "revoked secret tokens of environments. Do not accept one of them again",
    ),
    (
        "posthog_personoverridemapping",
        "old mapping of merged persons",
    ),
    (
        "posthog_teamdefaultevaluationcontext",
        "default evaluation contexts of environments",
    ),
    (
        "posthog_featureflagdashboards",
        "links between flags and dashboards",
    ),
    (
        "posthog_errortrackingissuefingerprint",
        "fingerprints of an older version",
    ),
    ("posthog_errortrackinggroup", "issues of an older version"),
    (
        "posthog_errortrackingbypassrule",
        "rules of error tracking that let events pass",
    ),
    (
        "posthog_errortrackingissuecohort",
        "links between issues and cohorts",
    ),
    (
        "posthog_errortrackingexternalreference",
        "links from issues to tickets elsewhere",
    ),
    (
        "posthog_errortrackingautocapturecontrols",
        "settings of the SDKs for errors",
    ),
    ("posthog_errortrackingsettings", "limits of error tracking"),
    (
        "posthog_errortrackingspikedetectionconfig",
        "settings for sudden increases of errors",
    ),
    (
        "posthog_errortrackingspikeevent",
        "history of sudden increases of errors",
    ),
    (
        "posthog_errortrackingalert",
        "alerts of error tracking. Make a destination for them",
    ),
    (
        "posthog_errortrackingalertdestination",
        "channels of the alerts of error tracking",
    ),
    (
        "posthog_errortrackingalertthread",
        "threads of the alerts of error tracking",
    ),
    ("posthog_errortrackingissuechange", "history of issues"),
    (
        "posthog_errortrackingissuesummary",
        "summaries of issues written by AI",
    ),
    (
        "posthog_errortrackingrecommendation",
        "advice about error tracking",
    ),
    ("posthog_dashboardtemplate", "own templates for dashboards"),
    ("posthog_datacolortheme", "own colours for charts"),
    (
        "posthog_filesystem",
        "folders of the sidebar. What is in them is copied",
    ),
    ("posthog_schemapropertygroup", "groups of properties"),
    (
        "posthog_schemapropertygroupproperty",
        "groups of properties",
    ),
    (
        "posthog_sessionrecordingviewed",
        "who has seen which recording",
    ),
];

/// Mapped tables that nobody misses: made again from the events, or technical.
/// The same for tables that are newer than `postgres-columns.json`. Their names are from the
/// schema of a real PostHog. They hold rules, which must not hide among unknown tables.
const LEFT_NEWER: &[(&str, &str)] = &[
    ("posthog_filesystemshortcut", "shortcuts of the sidebar"),
    (
        "posthog_eventfilterconfig",
        "filters that drop events when they arrive. The new instance stores such events: stop \
         sending them, or drop them in front of it",
    ),
    (
        "posthog_eventfilterpipelineoverride",
        "switches that drop all events of an environment. The new instance stores them",
    ),
    (
        "posthog_messagesuppression",
        "addresses that must not get messages. Export the list before you send any elsewhere",
    ),
    (
        "posthog_messagerecipientpreference",
        "what people want to get, and who has opted out. Export the list before you send \
         messages elsewhere",
    ),
    (
        "posthog_teameventsretentionconfig",
        "how long environments keep events. The new instance would keep them longer than you \
         may have promised: set it there",
    ),
    (
        "posthog_organizationeventsretentionconfig",
        "how long organizations keep events. The new instance would keep them longer than you \
         may have promised: set it there",
    ),
    (
        "feature_flags_teamfeatureflagpolicyconfig",
        "rules for flags: tags that they need, and the hosts that may ask for them",
    ),
];

/// Newer than the map too. PostHog fills them by itself, and nothing of a user is in them.
const BY_ITSELF: &[&str] = &[
    "lifecycle_op_person",
    "mcp_store_mcpservertemplate",
    "posthog_cohortcalculationhistory",
    "posthog_healthissue",
    "posthog_hogfunctiontemplate",
    "posthog_insightviewed",
    "posthog_remoteconfig",
];

/// PostHog makes a row of these for everybody. Only those count in which something is set.
const SETTINGS: &[&str] = &[
    "posthog_teameventsretentionconfig",
    "posthog_organizationeventsretentionconfig",
    "feature_flags_teamfeatureflagpolicyconfig",
];

/// Who must agree to a change. Without it somebody can do alone what they must not.
const APPROVALS: &str = "posthog_approvalpolicy";

/// Who may come in from which address.
const ADDRESSES: &str = "posthog_organizationiprestrictions";

const MADE_AGAIN: &[&str] = &["posthog_eventproperty", "posthog_materializedcolumnslot"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Copied,
    Checked,
    /// By the check `products`, for each product or thing that is left behind.
    Product,
    Left(&'static str),
    /// A history, or filled by PostHog itself: only a note.
    Filled(&'static str),
    MadeAgain,
}

fn fate(table: &str) -> Option<Fate> {
    if COPIED.contains(&table) {
        return Some(Fate::Copied);
    }
    if CHECKED.iter().any(|(name, _)| *name == table) {
        return Some(Fate::Checked);
    }
    if OTHERS.iter().any(|other| other.0 == table)
        || PRODUCTS.iter().any(|product| (product.postgres)(table))
    {
        return Some(Fate::Product);
    }
    if let Some((_, what)) = { LEFT.iter().chain(LEFT_NEWER) }.find(|(name, _)| *name == table) {
        return Some(Fate::Left(what));
    }
    if let Some(what) = ordinary::made(table) {
        return Some(Fate::Left(what));
    }
    if let Some(what) = ordinary::filled(table) {
        return Some(Fate::Filled(what));
    }
    let is_made = MADE_AGAIN.contains(&table) || BY_ITSELF.contains(&table);
    is_made.then_some(Fate::MadeAgain)
}

/// Names that sound like rules about who may do what.
fn sounds_like_access(table: &str) -> bool {
    let table = table.to_ascii_lowercase();
    let table = table.replace("accesstoken", "").replace("access_token", "");
    [
        "access",
        "permission",
        "privilege",
        "role",
        "acl",
        "restrict",
        "allowlist",
        "denylist",
    ]
    .iter()
    .any(|word| table.contains(word))
}

/// Of PostHog's framework: no rows that belong to the product.
fn is_technical(table: &str) -> bool {
    [
        "django_",
        "auth_",
        "celery",
        "_sqlx_migrations",
        "_persons_migrations",
        "axes_",
    ]
    .iter()
    .any(|start| table.starts_with(start))
}

/// Tables with rows that nothing copies. PostHog has many more tables than our map, and
/// a fork adds its own, so all of them are listed.
pub async fn postgres(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    /// Rows are counted up to this number.
    const ENOUGH: i64 = 1000;
    let schema = &ctx.schema;
    let main = schema
        .main
        .tables
        .iter()
        .map(|table| (&ctx.source.postgres, table));
    let persons = schema
        .persons
        .tables
        .iter()
        .filter(|_| schema.persons_apart);
    let persons = persons.map(|table| (&ctx.source.persons, table));
    let mut tables = Vec::new();
    for (database, (name, table)) in main.chain(persons) {
        // Views show rows of tables that are looked at anyway.
        if matches!(table.relkind.as_str(), "r" | "p") && *name != schema.person_table {
            tables.push((database, name.clone(), ident(name), Some(table.bytes)));
        }
    }
    let main = schema
        .main
        .elsewhere
        .iter()
        .map(|name| (&ctx.source.postgres, name));
    let persons = schema
        .persons
        .elsewhere
        .iter()
        .filter(|_| schema.persons_apart);
    let persons = persons.map(|name| (&ctx.source.persons, name));
    for (database, (namespace, name)) in main.chain(persons) {
        let path = format!("{}.{}", ident(namespace), ident(name));
        tables.push((database, format!("{namespace}.{name}"), path, None));
    }
    let mut unknown: Vec<(String, i64, Vec<Value>)> = Vec::new();
    for (database, name, path, bytes) in tables {
        // Here only if persons are in a table with another name.
        let fate = fate(&name).filter(|_| name != "posthog_person");
        if !matches!(
            fate,
            None | Some(Fate::Left(_) | Fate::Filled(_) | Fate::MadeAgain)
        ) {
            continue;
        }
        // Those without an environment come with PostHog, nobody made them.
        let shipped = ["posthog_dashboardtemplate", "posthog_datacolortheme"];
        let own = if shipped.contains(&name.as_str()) && schema.main.has(&name, "team_id") {
            "WHERE team_id IS NOT NULL"
        } else {
            ""
        };
        let own = if [APPROVALS, ADDRESSES].contains(&name.as_str())
            && schema.main.has(&name, "enabled")
        {
            "WHERE enabled"
        } else if name == "posthog_filesystem" && schema.main.has(&name, "type") {
            // The others are the things themselves, one row for each.
            "WHERE type = 'folder'"
        } else if SETTINGS.contains(&name.as_str()) {
            "s WHERE EXISTS (SELECT 1 FROM jsonb_each(to_jsonb(s) - 'team_id' - 'organization_id') v \
             WHERE v.value NOT IN ('null', 'false', '[]', '{}', '\"\"'))"
        } else {
            own
        };
        let sql = format!(
            "SELECT count(*) FROM (SELECT 1 FROM {path} {own} LIMIT {}) t",
            ENOUGH + 1
        );
        let query = database.query(sql).time(ctx.config.limits.count_time);
        let rows: Result<i64, SourceError> = query.scalar().await;
        let Some(rows) = answer(section, &format!("rows of {name}"), rows)? else {
            continue;
        };
        if rows == 0 {
            continue;
        }
        let shown = if rows > ENOUGH {
            json!(format!("more than {ENOUGH}"))
        } else {
            json!(rows)
        };
        match fate {
            Some(Fate::Left(what)) => {
                let reason = format!("is not copied: {what}");
                section.warn("tables", &name, &reason, rows);
                section.skip(&name, "nothing copies it", rows);
            }
            Some(Fate::Filled(what)) => {
                let reason = format!("is not copied: {what}");
                section.info("tables", &name, &reason, rows);
            }
            Some(_) if BY_ITSELF.contains(&name.as_str()) => {
                let reason = "is not copied: PostHog fills it by itself, and nothing that somebody \
                              has made is in it";
                section.info("tables", &name, reason, rows);
            }
            Some(_) => section.info("tables", &name, "is not copied, but made again", rows),
            None if name == APPROVALS => {
                let reason = "rules that say who must approve a change, such as one of a flag. The \
                              new instance has no such rules, so everybody who may edit could \
                              change it alone. Take the right to edit from those people, or accept it";
                section.block("tables", &name, reason, rows);
                section.skip(&name, "nothing copies it", rows);
            }
            None if name == ADDRESSES => {
                let reason = "only lets people in from some addresses. The new instance has no such \
                              rule, so they could come in from everywhere. Limit it in front of the \
                              new instance, such as in the proxy or firewall, or accept it";
                section.block("tables", &name, reason, rows);
                section.skip(&name, "nothing copies it", rows);
            }
            None => {
                if sounds_like_access(&name) && !is_technical(&name) {
                    let reason = "is not in our map and sounds like rules for access, which would \
                                  be lost. Find out what it does, and accept it if nobody gets more rights without it";
                    section.block("tables", &name, reason, rows);
                }
                unknown.push((
                    name.clone(),
                    bytes.unwrap_or(0),
                    vec![json!(name), shown, json!(bytes)],
                ));
            }
        }
    }
    unknown.sort_by_key(|(_, bytes, _)| std::cmp::Reverse(*bytes));
    let names = unknown
        .iter()
        .map(|(name, ..)| name)
        .filter(|name| !is_technical(name));
    let reason = "tables with rows outside our map, listed below. They are not \
                  copied. A fork or a newer version has added them: find out what is in them";
    section.warn("tables", "Postgres", reason, Found::of(names));
    section.whole_table(
        "Postgres tables with rows outside our map",
        &["table", "rows", "bytes"],
        unknown.into_iter().map(|(_, _, row)| row).collect(),
    );
    Ok(())
}

/// ClickHouse tables that a check or the copy reads, without `sharded_`. 3.1. Always the
/// whole name: a fork can add `events_archive`, and nobody would miss it here.
const READ: &[&str] = &[
    "events",
    "events_json",
    "adhoc_events_deletion",
    "person",
    "person_overrides",
    "person_distinct_id_overrides",
    "person_static_cohort",
    "session_replay_events",
    "session_recording_events",
    "heatmaps",
    "infi_clickhouse_orm_migrations",
];

/// Tables that PostHog fills from others or for itself, so nothing is lost with them:
/// counts of events, rates of currencies, its own load, and copies of rows of Postgres.
const DERIVED: &[&str] = &[
    "app_metrics",
    "app_metrics2",
    "channel_definition",
    "cohortpeople",
    "clickhouse_cleanup_deleted_persons",
    "clickhouse_cleanup_orphaned_distinct_ids",
    "clickhouse_cleanup_revived_distinct_ids",
    "clickhouse_cleanup_revived_persons",
    "conversion_goal_attributed_preaggregated",
    "distinct_id_usage",
    "duplicate_events",
    "error_tracking_issue_fingerprint_overrides",
    "events_json_recent",
    "events_recent",
    "exchange_rate",
    "experiment_exposures_preaggregated",
    "experiment_metric_events_preaggregated",
    "groups",
    "ingestion_warnings",
    "ingestion_warnings_v2",
    "marketing_conversions_preaggregated",
    "marketing_costs_preaggregated",
    "marketing_touchpoints_preaggregated",
    "person_distinct_id",
    "person_distinct_id2",
    "person_group_membership",
    "person_group_membership_config",
    "preaggregation_results",
    "precalculated_events",
    "precalculated_person_properties",
    "precalculated_person_property",
    "property_definitions",
    "property_values",
    "query_log_archive",
    "query_log_archive_v3",
    "raw_error_tracking_fingerprint_issue_state",
    "raw_sessions",
    "raw_sessions_v3",
    "series_values_preaggregated",
    "sessions",
    "tophog",
    "usage_report_events_preagg",
    "web_bot_definition",
    "web_bounces_dimensional_preaggregated",
    "web_goals_preaggregated",
    "web_overview_preaggregated",
    "web_pre_aggregated_bounces",
    "web_pre_aggregated_stats",
    "web_pre_aggregated_teams",
    "web_sessions_dimensional_preaggregated",
    "web_stats_dimensional_preaggregated",
    "web_stats_frustration_preaggregated",
    "web_stats_paths_preaggregated",
    "web_stats_paths_preaggregated_pathkey",
    "web_stats_preaggregated",
    "web_vitals_paths_preaggregated",
];

/// Lists of the attributes of logs, traces and metrics, made from those. They get a new
/// number with each version.
const DERIVED_NUMBERED: &[&str] = &["log_attributes", "trace_attributes", "metric_attributes"];

fn is_known_in_clickhouse(name: &str) -> bool {
    let name = name.strip_prefix("sharded_").unwrap_or(name);
    READ.contains(&name)
        || DERIVED.contains(&name)
        || DERIVED_NUMBERED
            .iter()
            .any(|start| name == *start || numbered(name, start))
        || PRODUCTS.iter().any(|product| (product.tables)(name))
}

/// The same for ClickHouse, with what the whole server has.
pub fn clickhouse(ctx: &Ctx<'_>, section: &mut Section) {
    let schema = &ctx.schema.clickhouse;
    let mut tables: Vec<_> = schema
        .tables
        .iter()
        .filter(|table| table.stores_rows() && table.rows != Some(0))
        .collect();
    tables.sort_by_key(|table| std::cmp::Reverse(table.bytes));
    let own: Vec<&String> = tables
        .iter()
        .filter(|table| table.database == schema.database)
        .map(|table| &table.name)
        .collect();
    let unknown: Vec<&String> = own
        .iter()
        .copied()
        .filter(|name| !is_known_in_clickhouse(name))
        .collect();
    for name in unknown.iter().filter(|name| **name == "log_entries") {
        let reason = "is not copied: console messages of recordings, and logs of plugins";
        section.warn("tables", name, reason, 1);
    }
    // An old install that was made into a sharded one keeps what it had, if nobody has
    // moved it.
    for name in &own {
        let sharded = format!("sharded_{name}");
        if own.contains(&&sharded) {
            let reason = "holds rows itself, and so does the table of the same name with \
                          `sharded_`. Only that one is read, so these rows would be lost. Move \
                          them there, or accept it if they are in both";
            if READ.contains(&name.as_str()) {
                section.block("tables", name, reason, 1);
            } else {
                section.warn("tables", name, reason, 1);
            }
        }
    }
    // Each by its name, for whoever only sees the findings.
    for name in unknown.iter().filter(|name| **name != "log_entries") {
        let reason = "a ClickHouse table with rows that nothing here reads. It is not copied";
        section.warn("tables", name, reason, 1);
    }
    let rows = tables.iter().map(|table| {
        let is_unknown = table.database == schema.database && unknown.contains(&&table.name);
        vec![
            json!(schema.label(table)),
            json!(table.rows),
            json!(table.bytes),
            json!(if is_unknown { "nothing reads it" } else { "" }),
        ]
    });
    let columns = ["table", "rows", "bytes", ""];
    section.whole_table("ClickHouse tables with rows", &columns, rows.collect());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::KNOWN;

    #[test]
    fn every_mapped_table_has_its_place() {
        let lost: Vec<&String> = KNOWN.keys().filter(|name| fate(name).is_none()).collect();
        assert!(lost.is_empty(), "{lost:?}");
        assert!(matches!(fate("posthog_filesystem"), Some(Fate::Left(_))));
        assert_eq!(fate("fork_project_access"), None);
        // No table is on two lists.
        for (table, _) in LEFT {
            assert!(
                !COPIED.contains(table) && !MADE_AGAIN.contains(table),
                "{table}"
            );
            assert!(CHECKED.iter().all(|(name, _)| name != table), "{table}");
            assert!(KNOWN.contains_key(*table), "{table}");
        }
    }

    #[test]
    fn newer_tables_are_on_one_list() {
        for (table, _) in LEFT_NEWER {
            assert!(matches!(fate(table), Some(Fate::Left(_))), "{table}");
            assert!(LEFT.iter().all(|(name, _)| name != table), "{table}");
            // With a newer map it belongs to `LEFT`.
            assert!(!KNOWN.contains_key(*table), "{table}");
        }
        for table in BY_ITSELF {
            assert_eq!(fate(table), Some(Fate::MadeAgain), "{table}");
            assert!(!KNOWN.contains_key(*table), "{table}");
        }
        // It has its own finding, and no other list may hide it.
        assert_eq!(fate(APPROVALS), None);
        assert_eq!(fate(ADDRESSES), None);
        // An ordinary table that is also on another list would get the wrong words.
        let mut seen = std::collections::BTreeSet::new();
        for table in ordinary::tables() {
            assert!(seen.insert(table), "{table}");
            assert!(!KNOWN.contains_key(table), "{table}");
            let expected = ordinary::made(table).map_or_else(
                || ordinary::filled(table).map(Fate::Filled),
                |what| Some(Fate::Left(what)),
            );
            assert_eq!(fate(table), expected, "{table}");
        }
    }

    /// `CHECKED` must not say that a check reads a table when none does.
    #[test]
    fn checks_name_the_tables_that_they_read() {
        for (table, check) in CHECKED {
            let source = match *check {
                "sign-in" | "access" | "projects" => include_str!("accounts.rs"),
                "persons" => include_str!("persons.rs"),
                "deletes" => include_str!("deletes.rs"),
                "flags" => include_str!("product.rs"),
                "recordings" => include_str!("recordings.rs"),
                "schema" => include_str!("instance.rs"),
                other => panic!("{other}"),
            };
            assert!(source.contains(table), "{table} in {check}");
        }
    }

    #[test]
    fn a_similar_name_is_another_table() {
        for name in [
            "events",
            "sharded_events",
            "logs34",
            "sharded_raw_sessions",
            "log_attributes2",
            "sharded_tophog",
            "exchange_rate",
        ] {
            assert!(is_known_in_clickhouse(name), "{name}");
        }
        for name in [
            "events_archive",
            "persons_vip",
            "logs_old",
            "web_orders",
            "metrics_kept",
            // What functions did, and events that were refused, are nowhere else.
            "hog_invocation_results_data",
            "events_dead_letter_queue",
        ] {
            assert!(!is_known_in_clickhouse(name), "{name}");
        }
    }

    #[test]
    fn finds_tables_about_access() {
        for table in ["fork_project_access", "TeamRoles", "team_permission"] {
            assert!(sounds_like_access(table), "{table}");
        }
        assert!(!sounds_like_access("posthog_oauthaccesstoken"));
        assert!(!sounds_like_access("posthog_notes"));
        assert!(is_technical("auth_permission"));
    }
}
