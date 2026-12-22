//! Which check looks at which table. Every table of the source that holds rows is either
//! copied, looked at by a check, or named here as left behind.

use serde_json::{Value, json};

use super::instance::COPIED;
use super::products::{OTHERS, PRODUCTS};
use super::{CheckError, Ctx, answer};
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
        "posthog_evaluationcontext",
        "evaluation contexts. Flags with one are evaluated everywhere at the new instance",
    ),
    (
        "posthog_featureflagevaluationcontext",
        "which flag belongs to which evaluation context. These flags are evaluated everywhere \
         at the new instance",
    ),
    (
        "posthog_teamdefaultevaluationcontext",
        "default evaluation contexts of environments",
    ),
    (
        "posthog_featureflagdashboards",
        "links between flags and dashboards",
    ),
    ("posthog_experimentholdout", "holdout groups of experiments"),
    ("posthog_buttontile", "buttons on dashboards"),
    ("posthog_dashboardtemplate", "own templates for dashboards"),
    ("posthog_datacolortheme", "own colours for charts"),
    ("posthog_filesystem", "folders of the sidebar"),
    (
        "event_definitions_eventdefinitionmetadata",
        "descriptions, owners and marks of events",
    ),
    (
        "event_definitions_propertydefinitionmetadata",
        "descriptions and marks of properties",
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
const MADE_AGAIN: &[&str] = &["posthog_eventproperty", "posthog_materializedcolumnslot"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Copied,
    Checked,
    /// By the check `products`, for each product or thing that is left behind.
    Product,
    Left(&'static str),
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
    if let Some((_, what)) = LEFT.iter().find(|(name, _)| *name == table) {
        return Some(Fate::Left(what));
    }
    MADE_AGAIN.contains(&table).then_some(Fate::MadeAgain)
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
        if !matches!(fate, None | Some(Fate::Left(_) | Fate::MadeAgain)) {
            continue;
        }
        let sql = format!(
            "SELECT count(*) FROM (SELECT 1 FROM {path} LIMIT {}) t",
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
            Some(_) => section.info("tables", &name, "is not copied, but made again", rows),
            None => {
                if sounds_like_access(&name) && !is_technical(&name) {
                    let reason = "is not in our map and sounds like rules for access, which would \
                                  be lost. Find out what it does";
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
    let reason = "tables with rows outside our map, listed below. They are not copied. Look for \
                  those that a fork has added";
    section.warn("tables", "Postgres", reason, Found::of(names));
    section.whole_table(
        "Postgres tables with rows outside our map",
        &["table", "rows", "bytes"],
        unknown.into_iter().map(|(_, _, row)| row).collect(),
    );
    Ok(())
}

/// Starts of names of ClickHouse tables that a check reads, or that PostHog fills again
/// from others. 3.1.
const CLICKHOUSE: &[&str] = &[
    "events",
    "person",
    "groups",
    "cohort",
    "adhoc_events_deletion",
    "session_replay_events",
    "session_recording_events",
    "ai_events",
    "heatmaps",
    "logs",
    "trace_spans",
    "metric",
    // Derived.
    "sessions",
    "raw_sessions",
    "property_values",
    "property_definitions",
    "app_metrics",
    "ingestion_warnings",
    "precalculated_",
    "preaggregation",
    "web_",
    "query_log_archive",
    "infi_clickhouse_orm_migrations",
];

/// The same for ClickHouse, with what the whole server has.
pub fn clickhouse(ctx: &Ctx<'_>, section: &mut Section) {
    let schema = &ctx.schema.clickhouse;
    let mut tables: Vec<_> = schema
        .tables
        .iter()
        .filter(|table| table.stores_rows() && table.rows != Some(0))
        .collect();
    tables.sort_by_key(|table| std::cmp::Reverse(table.bytes));
    let known = |name: &str| {
        let name = name.strip_prefix("sharded_").unwrap_or(name);
        CLICKHOUSE.iter().any(|start| name.starts_with(start)) || name.ends_with("_preaggregated")
    };
    let own = tables
        .iter()
        .filter(|table| table.database == schema.database);
    let unknown: Vec<&String> = own
        .filter(|table| !known(&table.name))
        .map(|table| &table.name)
        .collect();
    for name in unknown.iter().filter(|name| **name == "log_entries") {
        let reason = "is not copied: console messages of recordings, and logs of plugins";
        section.warn("tables", name, reason, 1);
    }
    let reason = "tables with rows that nothing reads, marked below. They are not copied";
    section.warn("tables", "ClickHouse", reason, Found::of(&unknown));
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
        assert!(matches!(
            fate("posthog_evaluationcontext"),
            Some(Fate::Left(_))
        ));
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
    fn finds_tables_about_access() {
        for table in ["fork_project_access", "TeamRoles", "team_permission"] {
            assert!(sounds_like_access(table), "{table}");
        }
        assert!(!sounds_like_access("posthog_oauthaccesstoken"));
        assert!(!sounds_like_access("posthog_notes"));
        assert!(is_technical("auth_permission"));
    }
}
