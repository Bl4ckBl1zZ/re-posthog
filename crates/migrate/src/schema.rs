//! What the source really has. Everything is decided by the tables and columns that
//! exist, never by a version number: there are no releases any more, and a fork can
//! add its own. See page 02 of `docs/compat/migration`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::source::{ReadOnlyClickHouse, ReadOnlyPostgres, Source, SourceError};

/// The columns that PostHog is known to have.
#[derive(Debug, Deserialize)]
pub struct KnownTable {
    pub columns: BTreeMap<String, KnownColumn>,
    /// Gone from the code, but the column can still be there.
    #[serde(default)]
    pub removed: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct KnownColumn {
    #[serde(rename = "type")]
    pub kind: String,
    /// The migration that added it.
    #[serde(default)]
    pub since: String,
}

pub static KNOWN: LazyLock<BTreeMap<String, KnownTable>> = LazyLock::new(|| {
    let file = include_str!("../../../docs/compat/migration/postgres-columns.json");
    serde_json::from_str(file).unwrap_or_default()
});

/// Tables that live in the persons database.
pub const PERSON_TABLES: [&str; 18] = [
    "posthog_person",
    "posthog_person_new",
    "posthog_persondistinctid",
    "posthog_personlessdistinctid",
    "posthog_personoverride",
    "posthog_personoverridemapping",
    "posthog_flatpersonoverride",
    "posthog_pendingpersonoverride",
    "posthog_featureflaghashkeyoverride",
    "posthog_cohortpeople",
    "posthog_group",
    "posthog_grouptypemapping",
    "lifecycle_op",
    "lifecycle_op_person",
    "person_publish_outbox",
    "person_tombstone_publish_queue",
    "person_pg_cleanup_queue",
    "_sqlx_migrations",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// As Postgres prints it, such as `character varying(400)`.
    pub kind: String,
    pub nullable: bool,
    pub default: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// `r` table, `p` partitioned, `v` view, `m` materialised view, `f` foreign.
    pub relkind: String,
    pub columns: BTreeMap<String, Column>,
    pub primary_key: Vec<String>,
    /// From the statistics, not counted.
    pub rows_estimate: i64,
    pub bytes: i64,
}

impl Table {
    pub fn has(&self, column: &str) -> bool {
        self.columns.contains_key(column)
    }
}

/// Tables of one Postgres database that a query finds without naming a schema.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PostgresSchema {
    pub tables: BTreeMap<String, Table>,
    /// Schema and name of all others.
    pub elsewhere: Vec<(String, String)>,
}

impl PostgresSchema {
    pub async fn read(source: &ReadOnlyPostgres) -> Result<Self, SourceError> {
        type Relation = (String, String, bool, String, f32, i64, Vec<String>);
        // The size of a table needs a lock on it. If something else holds one, what the
        // statistics say will do: the rest of the check must not fail for that.
        let ask = async |size: &str| {
            let sql = format!(
                "SELECT n.nspname::text, c.relname::text, pg_table_is_visible(c.oid), \
                 c.relkind::text, c.reltuples, \
                 CASE WHEN c.relkind IN ('r', 'm') THEN {size} ELSE 0 END, \
                 coalesce((SELECT array_agg(a.attname::text ORDER BY k.n) FROM pg_index i, \
                   unnest(i.indkey::int[]) WITH ORDINALITY k (attnum, n), pg_attribute a \
                   WHERE i.indrelid = c.oid AND i.indisprimary AND a.attrelid = c.oid \
                   AND a.attnum = k.attnum), '{{}}') \
                 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
                 AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
                 AND n.nspname NOT LIKE 'pg\\_%' ORDER BY 1, 2"
            );
            source.query(sql).all::<Relation>().await
        };
        let (mut size, pages) = ("pg_total_relation_size", "relpages::bigint * 8192");
        let relations = match ask("pg_total_relation_size(c.oid)").await {
            Err(SourceError::Locked { .. }) => {
                size = "";
                ask(&format!("c.{pages}")).await?
            }
            result => result?,
        };
        let size = if size.is_empty() {
            format!("p.{pages}")
        } else {
            format!("{size}(p.oid)")
        };
        // The size of a partitioned table is that of its partitions.
        let partitions: Vec<(String, f64, i64)> = source
            .query(format!(
                "SELECT c.relname::text, sum(greatest(p.reltuples, 0))::float8, \
                 sum({size})::bigint \
                 FROM pg_class c JOIN pg_inherits i ON i.inhparent = c.oid \
                 JOIN pg_class p ON p.oid = i.inhrelid \
                 WHERE c.relkind = 'p' AND pg_table_is_visible(c.oid) GROUP BY 1"
            ))
            .all()
            .await?;
        type Attribute = (String, String, String, bool, Option<String>);
        let ask = async |default: &str| {
            let sql = format!(
                "SELECT c.relname::text, a.attname::text, format_type(a.atttypid, a.atttypmod), \
                 NOT a.attnotnull, {default} \
                 FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
                 WHERE a.attnum > 0 AND NOT a.attisdropped AND NOT c.relispartition \
                 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND pg_table_is_visible(c.oid) \
                 AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
                 AND n.nspname NOT LIKE 'pg\\_%'"
            );
            source.query(sql).all::<Attribute>().await
        };
        // This needs a lock too. A default that is not known only means that more columns
        // of a fork are named.
        const DEFAULT: &str = "pg_get_expr(d.adbin, d.adrelid)";
        let columns = match ask(DEFAULT).await {
            Err(SourceError::Locked { .. }) => {
                let others = format!(
                    "CASE WHEN d.adrelid NOT IN (SELECT relation FROM pg_locks \
                     WHERE relation IS NOT NULL AND mode = 'AccessExclusiveLock') THEN {DEFAULT} END"
                );
                match ask(&others).await {
                    Err(SourceError::Locked { .. }) => ask("NULL::text").await?,
                    result => result?,
                }
            }
            result => result?,
        };
        let mut schema = Self::default();
        for (namespace, name, visible, relkind, rows, bytes, primary_key) in relations {
            if !visible {
                schema.elsewhere.push((namespace, name));
                continue;
            }
            #[allow(clippy::cast_possible_truncation)]
            let table = Table {
                relkind,
                columns: BTreeMap::new(),
                primary_key,
                rows_estimate: rows as i64,
                bytes,
            };
            schema.tables.insert(name, table);
        }
        for (name, rows, bytes) in partitions {
            if let Some(table) = schema.tables.get_mut(&name) {
                #[allow(clippy::cast_possible_truncation)]
                {
                    table.rows_estimate = rows as i64;
                }
                table.bytes = bytes;
            }
        }
        for (table, name, kind, nullable, default) in columns {
            if let Some(table) = schema.tables.get_mut(&table) {
                let column = Column {
                    kind,
                    nullable,
                    default,
                };
                table.columns.insert(name, column);
            }
        }
        Ok(schema)
    }

    pub fn has(&self, table: &str, column: &str) -> bool {
        self.tables
            .get(table)
            .is_some_and(|table| table.has(column))
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ChColumn {
    #[serde(rename = "type")]
    pub kind: String,
    /// `DEFAULT`, `MATERIALIZED`, `ALIAS` or empty.
    pub default_kind: String,
    pub comment: String,
}

impl ChColumn {
    /// A copy of a JSON property, or computed. Never copied.
    pub fn is_materialised(&self) -> bool {
        matches!(self.default_kind.as_str(), "MATERIALIZED" | "ALIAS")
            || self.comment.starts_with("column_materializer::")
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ChTable {
    pub database: String,
    pub name: String,
    pub engine: String,
    pub engine_full: String,
    pub sorting_key: String,
    pub partition_key: String,
    pub rows: Option<u64>,
    pub bytes: Option<u64>,
    #[serde(skip)]
    pub columns: BTreeMap<String, ChColumn>,
}

impl ChTable {
    pub fn has(&self, column: &str) -> bool {
        self.columns.contains_key(column)
    }

    /// Holds its rows itself, unlike a view, a queue or a Distributed table.
    pub fn stores_rows(&self) -> bool {
        self.engine.contains("MergeTree")
    }

    /// For SQL.
    pub fn path(&self) -> String {
        use crate::source::ident;
        format!("{}.{}", ident(&self.database), ident(&self.name))
    }

    /// Cluster, database and table behind a Distributed table.
    fn target(&self) -> Option<[String; 3]> {
        let arguments = self.engine_full.strip_prefix("Distributed(")?;
        let mut parts = arguments.split([',', ')']).map(|part| {
            let part = part.trim().trim_matches(['\'', '`', '"']);
            part.to_owned()
        });
        Some([parts.next()?, parts.next()?, parts.next()?])
    }
}

#[derive(Debug, Clone, Default)]
pub struct ClickHouseSchema {
    pub database: String,
    pub tables: Vec<ChTable>,
    /// Shards per cluster.
    pub shards: BTreeMap<String, u64>,
    pub rights: Rights,
}

/// What a login may see. ClickHouse leaves tables without a grant out of its catalog,
/// so they look as if they did not exist.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rights {
    /// Every table of the database of the source.
    pub database: bool,
    /// Every table of the server.
    pub server: bool,
}

impl Rights {
    /// From the lines of `SHOW GRANTS`. Everything that is not understood counts as a
    /// missing right.
    fn of(grants: &[String], database: &str) -> Self {
        let mut rights = Self::default();
        let mut taken = Vec::new();
        for line in grants {
            let (is_grant, rest) = if let Some(rest) = line.strip_prefix("GRANT ") {
                (true, rest)
            } else if let Some(rest) = line.strip_prefix("REVOKE ") {
                (false, rest)
            } else {
                continue;
            };
            // Without `ON` it is a role, whose rights we cannot see here.
            let Some((privileges, rest)) = rest.split_once(" ON ") else {
                continue;
            };
            let end = if is_grant { " TO " } else { " FROM " };
            let target = rest.split(end).next().unwrap_or_default();
            // `SELECT(column)` shows a part of a table only.
            let shows = privileges.split(',').map(str::trim).any(|privilege| {
                matches!(privilege, "ALL" | "SELECT" | "SHOW" | "SHOW TABLES")
                    || !is_grant && privilege.starts_with("SELECT(")
            });
            if !shows {
                continue;
            }
            let (on, table) = target.split_once('.').unwrap_or((target, ""));
            let on = on.trim_matches('`');
            let table = table.trim_matches('`');
            let everywhere = on == "*";
            let here = everywhere
                || on == database
                || on
                    .strip_suffix('*')
                    .is_some_and(|start| database.starts_with(start));
            if is_grant {
                if table == "*" {
                    rights.server |= everywhere;
                    rights.database |= here;
                }
            } else {
                taken.push((here, on == "system"));
            }
        }
        for (here, system) in taken {
            rights.database &= !here;
            rights.server &= system && !here;
        }
        rights
    }
}

impl ClickHouseSchema {
    pub async fn read(source: &ReadOnlyClickHouse) -> Result<Self, SourceError> {
        const OURS: &str = "NOT IN ('system', 'information_schema', 'INFORMATION_SCHEMA')";
        let mut tables: Vec<ChTable> = source
            .query(format!(
                "SELECT database, name, engine, engine_full, sorting_key, partition_key, \
                 total_rows AS rows, total_bytes AS bytes FROM system.tables \
                 WHERE database {OURS} AND NOT is_temporary ORDER BY database, name"
            ))
            .all()
            .await?;
        #[derive(Deserialize)]
        struct Row {
            database: String,
            table: String,
            name: String,
            #[serde(flatten)]
            column: ChColumn,
        }
        // An ephemeral column holds nothing and cannot be read: it only exists while rows
        // are inserted. So for us it is not there.
        let columns: Vec<Row> = source
            .query(format!(
                "SELECT database, table, name, type, default_kind, comment \
                 FROM system.columns WHERE database {OURS} AND default_kind != 'EPHEMERAL'"
            ))
            .all()
            .await?;
        let mut by_table: BTreeMap<(String, String), BTreeMap<String, ChColumn>> = BTreeMap::new();
        for row in columns {
            let table = by_table.entry((row.database, row.table)).or_default();
            table.insert(row.name, row.column);
        }
        for table in &mut tables {
            let key = (table.database.clone(), table.name.clone());
            table.columns = by_table.remove(&key).unwrap_or_default();
        }
        #[derive(Deserialize)]
        struct Cluster {
            cluster: String,
            shards: u64,
        }
        let clusters = source.query(
            "SELECT cluster, uniqExact(shard_num) AS shards FROM system.clusters GROUP BY cluster",
        );
        let clusters: Vec<Cluster> = clusters.all().await?;
        let grants = match source.grants().await {
            Err(error) if error.is_fatal() => return Err(error),
            // Rights that are not known count as missing.
            grants => grants.unwrap_or_default(),
        };
        Ok(Self {
            rights: Rights::of(&grants, source.database()),
            database: source.database().to_owned(),
            tables,
            shards: clusters
                .into_iter()
                .map(|c| (c.cluster, c.shards))
                .collect(),
        })
    }

    pub fn table(&self, database: &str, name: &str) -> Option<&ChTable> {
        self.tables
            .iter()
            .find(|table| table.database == database && table.name == name)
    }

    /// Its name, with the database if that is not the one of the source.
    pub fn label(&self, table: &ChTable) -> String {
        if table.database == self.database {
            table.name.clone()
        } else {
            format!("{}.{}", table.database, table.name)
        }
    }

    /// The table that holds the rows of `name`: the one behind the Distributed
    /// table, else `sharded_<name>`, else `name` itself on old installs.
    pub fn data(&self, name: &str) -> Option<&ChTable> {
        let own = self.table(&self.database, name);
        if let Some([_, database, table]) = own.and_then(ChTable::target) {
            let database = if database.is_empty() {
                &self.database
            } else {
                &database
            };
            if let Some(table) = self.table(database, &table) {
                return Some(table);
            }
        }
        let sharded = self.table(&self.database, &format!("sharded_{name}"));
        [sharded, own]
            .into_iter()
            .flatten()
            .find(|table| table.stores_rows())
    }

    /// Distributed tables whose data is on several shards. We read one server, so we
    /// would miss rows.
    pub fn split_over_shards(&self) -> Vec<(String, u64)> {
        let tables = self.tables.iter().filter_map(|table| {
            let [cluster, _, _] = table.target()?;
            let shards = *self.shards.get(&cluster)?;
            (shards > 1).then(|| (table.name.clone(), shards))
        });
        tables.collect()
    }
}

/// The shape of the whole source.
#[derive(Debug, Clone)]
pub struct SourceSchema {
    pub main: PostgresSchema,
    pub persons: PostgresSchema,
    /// The person tables are in the persons database.
    pub persons_apart: bool,
    pub clickhouse: ClickHouseSchema,
    /// `PERSON_TABLE_NAME` of the source.
    pub person_table: String,
}

impl SourceSchema {
    pub async fn read(source: &Source, person_table: Option<&str>) -> Result<Self, SourceError> {
        let main = PostgresSchema::read(&source.postgres).await?;
        let person_table = person_table.unwrap_or("posthog_person").to_owned();
        let own_database = source.has_own_persons_database();
        let persons = if own_database {
            PostgresSchema::read(&source.persons).await?
        } else {
            main.clone()
        };
        Ok(Self {
            persons_apart: own_database && persons.tables.contains_key(&person_table),
            main,
            persons,
            clickhouse: ClickHouseSchema::read(&source.clickhouse).await?,
            person_table,
        })
    }

    fn holds_persons(&self, table: &str) -> bool {
        self.persons_apart && (PERSON_TABLES.contains(&table) || table == self.person_table)
    }

    /// A Postgres table in the database where it is in use.
    pub fn postgres(&self, table: &str) -> Option<&Table> {
        if self.holds_persons(table) {
            return self.persons.tables.get(table);
        }
        self.main.tables.get(table)
    }

    /// The connection for a table.
    pub fn connection<'a>(&self, source: &'a Source, table: &str) -> &'a ReadOnlyPostgres {
        if self.holds_persons(table) {
            &source.persons
        } else {
            &source.postgres
        }
    }

    pub fn has(&self, table: &str, column: &str) -> bool {
        self.postgres(table).is_some_and(|table| table.has(column))
    }
}

/// How a column differs from the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeChange {
    Same,
    /// Integer to bigint, or another length.
    Harmless,
    Different,
}

/// Compares a real type with the notation of `postgres-columns.json`.
pub fn compare_type(known: &str, real: &str) -> TypeChange {
    let family = |kind: &str| -> (&'static str, bool) {
        let kind = kind.to_ascii_lowercase();
        let list = kind.starts_with("array of") || kind.ends_with("[]");
        let kind = kind.trim_start_matches("array of ").trim_end_matches("[]");
        let word = kind.split(['(', ' ']).next().unwrap_or_default();
        let name = match word {
            "varchar" | "character" | "char" | "text" => "text",
            "integer" | "bigint" | "smallint" | "int" | "serial" | "bigserial" => "integer",
            "timestamptz" | "timestamp" | "datetime" => "time",
            "jsonb" | "json" => "json",
            "float8" | "double" | "real" => "float",
            "numeric" | "decimal" => "numeric",
            "boolean" | "bool" => "boolean",
            "uuid" => "uuid",
            "bytea" => "bytea",
            "date" => "date",
            "interval" => "interval",
            "inet" => "inet",
            // `FK -> x`: the type is that of the other table.
            _ => "",
        };
        (name, list)
    };
    let (a, b) = (family(known), family(real));
    if a.0.is_empty() || b.0.is_empty() {
        return TypeChange::Same;
    }
    if a != b {
        return TypeChange::Different;
    }
    let plain = |text: &str| {
        let text = text.to_ascii_lowercase();
        let text = text.replace("character varying", "varchar");
        let text = text.replace("timestamp with time zone", "timestamptz");
        text.replace(" identity", "").replace(" unique", "")
    };
    if plain(known) == plain(real) {
        TypeChange::Same
    } else {
        TypeChange::Harmless
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_rights_of_a_login() {
        let of = |lines: &[&str]| {
            let lines: Vec<String> = lines.iter().map(|line| (*line).to_owned()).collect();
            let rights = Rights::of(&lines, "posthog");
            (rights.database, rights.server)
        };
        assert_eq!(of(&[]), (false, false));
        assert_eq!(of(&["GRANT SELECT ON posthog.* TO m"]), (true, false));
        let names = "GRANT SHOW TABLES, SHOW COLUMNS ON *.* TO m";
        assert_eq!(of(&[names]), (true, true));
        assert_eq!(
            of(&["GRANT ALL ON *.* TO m WITH GRANT OPTION"]),
            (true, true)
        );
        assert_eq!(of(&["GRANT SELECT, INSERT ON post*.* TO m"]), (true, false));
        // One table, one column, another database, another right, a role.
        for few in [
            "GRANT SELECT ON posthog.events TO m",
            "GRANT SELECT(uuid) ON posthog.* TO m",
            "GRANT SELECT ON `other`.* TO m",
            "GRANT INSERT ON *.* TO m",
            "GRANT reader TO m",
        ] {
            assert_eq!(of(&[few]), (false, false), "{few}");
        }
        let all = "GRANT SELECT ON *.* TO m";
        let hidden = "REVOKE SELECT ON posthog.logs34 FROM m";
        assert_eq!(of(&[all, hidden]), (false, false));
        let column = "REVOKE SELECT(body) ON posthog.logs34 FROM m";
        assert_eq!(of(&[all, column]), (false, false));
        assert_eq!(of(&[all, "REVOKE SELECT ON other.x FROM m"]), (true, false));
        assert_eq!(
            of(&[all, "REVOKE SELECT ON system.users FROM m"]),
            (true, true)
        );
    }

    #[test]
    fn the_map_is_there() {
        assert!(KNOWN.len() > 100);
        assert!(KNOWN["posthog_team"].columns.contains_key("api_token"));
        assert!(
            KNOWN["posthog_organization"]
                .removed
                .contains_key("is_hipaa")
        );
    }

    #[test]
    fn compares_types() {
        use TypeChange::{Different, Harmless, Same};
        for (known, real, want) in [
            ("varchar(400)", "character varying(400)", Same),
            ("varchar(400)", "character varying(200)", Harmless),
            ("integer identity", "bigint", Harmless),
            ("integer", "integer", Same),
            ("uuid", "text", Different),
            ("jsonb", "text", Different),
            ("array of char", "character varying(100)[]", Harmless),
            ("array of char", "text", Different),
            ("FK -> posthog.team", "integer", Same),
        ] {
            assert_eq!(compare_type(known, real), want, "{known} {real}");
        }
    }

    #[test]
    fn finds_the_table_behind_a_distributed_one() {
        let table = |name: &str, engine: &str, full: &str| ChTable {
            database: "posthog".into(),
            name: name.into(),
            engine: engine.into(),
            engine_full: full.into(),
            sorting_key: String::new(),
            partition_key: String::new(),
            rows: None,
            bytes: None,
            columns: BTreeMap::new(),
        };
        let full = "Distributed('main', 'posthog', 'other_events', sipHash64(distinct_id))";
        let mut schema = ClickHouseSchema {
            database: "posthog".into(),
            tables: vec![
                table("events", "Distributed", full),
                table("other_events", "ReplicatedReplacingMergeTree", ""),
                table("person", "ReplacingMergeTree", ""),
                table("kafka_x", "Kafka", ""),
            ],
            shards: BTreeMap::from([("main".into(), 1)]),
            rights: Rights::default(),
        };
        assert_eq!(schema.data("events").unwrap().name, "other_events");
        assert_eq!(schema.data("person").unwrap().name, "person");
        assert!(schema.data("kafka_x").is_none());
        assert!(schema.split_over_shards().is_empty());
        schema.shards.insert("main".into(), 2);
        assert_eq!(schema.split_over_shards(), [("events".to_owned(), 2)]);
    }
}
