//! Persons, distinct ids, groups and static cohorts. Postgres is the truth.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::json;

use super::{CheckError, Ctx, Look, answer, look};
use crate::progress::Severity;
use crate::report::{Found, Section};
use crate::source::{SourceError, ident};

pub async fn persons(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let name = ctx.schema.person_table.as_str();
    let Some(table) = ctx.schema.postgres(name) else {
        section.block(
            "persons",
            name,
            "there is no person table. Is it the right database, and may the login read it?",
            1,
        );
        return Ok(());
    };
    let person = ident(name);
    section.fact(
        "person table",
        match table.relkind.as_str() {
            "p" => format!("{name}, partitioned"),
            "v" => format!("{name}, a view"),
            _ => name.to_owned(),
        },
    );
    let live = if table.has("is_deleted") {
        "NOT is_deleted"
    } else {
        "true"
    };
    let gone = if table.has("is_deleted") {
        "is_deleted"
    } else {
        "false"
    };
    let sql = format!(
        "SELECT team_id::bigint, count(*) FILTER (WHERE {live}), count(*) FILTER (WHERE {gone}) \
         FROM {person} GROUP BY 1 ORDER BY 1"
    );
    // None: they could not be counted, which is not the same as none.
    let postgres: Option<BTreeMap<i64, (i64, i64)>> =
        match ctx.pg(name, sql).all::<(i64, i64, i64)>().await {
            Ok(rows) => {
                section.skip(
                    "persons",
                    "deleted at the source",
                    rows.iter().map(|row| row.2).sum(),
                );
                let rows = rows.into_iter();
                Some(
                    rows.map(|(team, live, gone)| (team, (live, gone)))
                        .collect(),
                )
            }
            Err(error) if error.is_limit() && table.rows_estimate > 0 => {
                section.fact("persons (estimate)", table.rows_estimate);
                None
            }
            Err(error) => {
                answer::<(), _>(section, "persons per environment", Err(error))?;
                None
            }
        };
    clickhouse_persons(ctx, section, postgres.as_ref()).await?;

    strangers(ctx, section, &person, postgres.as_ref()).await?;
    let keys = keys(ctx, name, ("team_id", "uuid", "uuid"), live, &[]).await;
    if let Some(keys) = answer(section, "persons with the same uuid", keys)? {
        let twins: i64 = keys.values().map(|keys| keys.repeated).sum();
        let reason = "uuids used by more than one person of a project. They become one person \
                      with all their distinct ids";
        section.warn("persons", name, reason, twins);
    }
    distinct_ids(ctx, section, &person, live).await?;
    waiting(ctx, section).await?;
    groups(ctx, section).await?;
    static_cohorts(ctx, section).await?;
    overrides(ctx, section).await
}

/// Persons of environments that Postgres does not know. They are not copied.
async fn strangers(
    ctx: &Ctx<'_>,
    section: &mut Section,
    person: &str,
    counts: Option<&BTreeMap<i64, (i64, i64)>>,
) -> Result<(), CheckError> {
    let teams: Vec<(i64,)> = ctx
        .pg("posthog_team", "SELECT id::bigint FROM posthog_team")
        .all()
        .await?;
    let teams: BTreeSet<i64> = teams.into_iter().map(|team| team.0).collect();
    let found: BTreeMap<i64, i64> = if let Some(counts) = counts {
        counts
            .iter()
            .map(|(team, (live, _))| (*team, *live))
            .collect()
    } else {
        // Jumps from one to the next in the index on (team_id, ...), so it is quick for
        // tables that are too large to count.
        let sql = format!(
            "WITH RECURSIVE t (team) AS (SELECT min(team_id)::bigint FROM {person} UNION ALL \
             SELECT (SELECT min(p.team_id)::bigint FROM {person} p WHERE p.team_id > t.team) \
             FROM t WHERE t.team IS NOT NULL) SELECT team FROM t WHERE team IS NOT NULL"
        );
        let rows: Result<Vec<(i64,)>, _> = ctx.pg(&ctx.schema.person_table, sql).all().await;
        let rows = answer(section, "environments of persons", rows)?;
        let rows = rows.unwrap_or_default().into_iter();
        // At least one.
        rows.map(|row| (row.0, 1)).collect()
    };
    for (team, count) in found {
        if count > 0 && !teams.contains(&team) {
            let reason = "persons of an environment that no longer exists. They are not copied";
            section.warn("persons", &format!("environment {team}"), reason, count);
            section.skip("persons", "their environment no longer exists", count);
        }
    }
    Ok(())
}

/// Different second values of a key, for one first value.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Keys {
    distinct: i64,
    /// Those that occur more than once.
    repeated: i64,
}

/// Counts different keys of two columns, by the first one, in ranges of the key. A single
/// query would sort or hash them all, and Postgres does that on its disk.
///
/// With an index on both columns each range is read once. Without one, each range reads
/// the table and keeps only its own rows in memory.
async fn keys(
    ctx: &Ctx<'_>,
    table: &str,
    (first, second, second_type): (&str, &str, &str),
    condition: &str,
    only: &[i64],
) -> Result<BTreeMap<i64, Keys>, SourceError> {
    /// Rows of one range: 10 to 20 MB, less than `work_mem`.
    const RANGE: i64 = 100_000;
    let only_sql = if only.is_empty() {
        "true".to_owned()
    } else {
        format!("{first} = ANY($3)")
    };
    let mut out: BTreeMap<i64, Keys> = BTreeMap::new();
    let mut after: Option<(i64, String)> = None;
    loop {
        // From the last key on, since more rows with it can follow.
        let from = if after.is_some() {
            format!("({first}, {second}) >= ($1, $2::text::{second_type})")
        } else {
            "$1::bigint IS NULL AND $2::text IS NULL".to_owned()
        };
        let sql = format!(
            "WITH range AS (SELECT {first}::bigint AS a, {second} AS b FROM {} WHERE {condition} \
             AND {only_sql} AND {from} ORDER BY {first}, {second} LIMIT {RANGE}), \
             last AS (SELECT a, b FROM range ORDER BY a DESC, b DESC LIMIT 1), \
             full_range AS (SELECT count(*) = {RANGE} AS is_full FROM range), \
             keys AS (SELECT a, b, count(*) AS n FROM range GROUP BY a, b) \
             SELECT k.a, count(*) FILTER (WHERE NOT (f.is_full AND (k.a, k.b) = (l.a, l.b))), \
             count(*) FILTER (WHERE n > 1 AND NOT (f.is_full AND (k.a, k.b) = (l.a, l.b))), \
             f.is_full, l.a, l.b::text FROM keys k, last l, full_range f \
             GROUP BY k.a, f.is_full, l.a, l.b",
            ident(table)
        );
        let (a, b) = after.clone().unzip();
        let mut query = ctx.pg(table, sql).bind(a).bind(b);
        if !only.is_empty() {
            query = query.bind(only.to_vec());
        }
        let rows: Vec<(i64, i64, i64, bool, i64, String)> = query.all().await?;
        for (a, distinct, repeated, ..) in &rows {
            let sum = out.entry(*a).or_default();
            sum.distinct += distinct;
            sum.repeated += repeated;
        }
        let Some((_, _, _, true, a, b)) = rows.into_iter().next() else {
            return Ok(out);
        };
        let next = Some((a, b));
        if next == after {
            return Err(SourceError::Answer {
                server: "Postgres".into(),
                detail: format!("one key of {table} has more than {RANGE} rows"),
            });
        }
        after = next;
        ctx.say(&format!("  {table}, up to {first} {a}"));
    }
}

/// Distinct ids whose person does not exist, in ranges of the primary key. The person is
/// looked up in its index for each one: a join of both tables would go over the disk.
async fn orphans(
    ctx: &Ctx<'_>,
    person: &str,
    own_live: &str,
    live: &str,
) -> Result<i64, CheckError> {
    const TABLE: &str = "posthog_persondistinctid";
    const RANGE: i64 = 50_000;
    let live = live.replace("is_deleted", "p.is_deleted");
    let sql = format!(
        "SELECT max(d.id)::bigint, count(*) FILTER (WHERE {own_live} AND \
         (SELECT 1 FROM {person} p WHERE p.team_id = d.team_id AND p.id = d.person_id AND {live} \
          LIMIT 1) IS NULL) \
         FROM (SELECT * FROM {TABLE} WHERE id > $1 ORDER BY id LIMIT {RANGE}) d"
    );
    let (mut after, mut total) = (i64::MIN, 0);
    loop {
        let query = ctx.pg(TABLE, sql.clone()).bind(after);
        let range = format!("distinct ids/{after}");
        let (last, found): (Option<i64>, i64) = ctx.part(&range, query.one()).await?;
        total += found;
        let Some(last) = last else { return Ok(total) };
        after = last;
    }
}

async fn clickhouse_persons(
    ctx: &Ctx<'_>,
    section: &mut Section,
    postgres: Option<&BTreeMap<i64, (i64, i64)>>,
) -> Result<(), CheckError> {
    #[derive(Deserialize)]
    struct Row {
        team: i64,
        persons: i64,
    }
    let mut clickhouse = BTreeMap::new();
    if let Some(table) = ctx.schema.clickhouse.data("person") {
        let sql = format!(
            "SELECT team_id AS team, uniqExact(id) AS persons FROM {} \
             WHERE (team_id, id) NOT IN (SELECT team_id, id FROM {} WHERE is_deleted = 1) \
             GROUP BY team ORDER BY team",
            table.path(),
            table.path()
        );
        let rows = ctx.ch(sql).all::<Row>().await;
        if let Some(rows) = answer(section, "persons in ClickHouse", rows)? {
            clickhouse.extend(rows.into_iter().map(|row| (row.team, row.persons)));
        }
    }
    let teams = postgres.into_iter().flat_map(BTreeMap::keys);
    let teams = teams.chain(clickhouse.keys());
    let teams: std::collections::BTreeSet<i64> = teams.copied().collect();
    let rows = teams.into_iter().map(|team| {
        let counts = postgres.map(|counts| counts.get(&team).copied().unwrap_or_default());
        let known = |count: Option<i64>| count.map_or(json!("not known"), |count| json!(count));
        vec![
            json!(team),
            known(counts.map(|counts| counts.0)),
            known(counts.map(|counts| counts.1)),
            json!(clickhouse.get(&team)),
        ]
    });
    let columns = [
        "environment",
        "persons",
        "deleted",
        "in ClickHouse (only compared)",
    ];
    section.table("Persons", &columns, rows.collect());
    Ok(())
}

async fn distinct_ids(
    ctx: &Ctx<'_>,
    section: &mut Section,
    person: &str,
    live: &str,
) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_persondistinctid";
    if ctx.has_table(TABLE) {
        let deleted = ctx.schema.has(TABLE, "is_deleted");
        let own_live = if deleted { "NOT d.is_deleted" } else { "true" };
        section.fact("distinct ids", ctx.count(TABLE, "true").await?);
        if deleted {
            let gone = answer(
                section,
                "deleted distinct ids",
                ctx.count(TABLE, "is_deleted").await,
            )?;
            section.skip(
                "distinct ids",
                "deleted at the source",
                gone.map_or(0, |c| c.rows),
            );
        }
        let orphans = orphans(ctx, person, own_live, live).await;
        if let Some(orphans) = answer(section, "distinct ids without a person", orphans)? {
            section.skip("distinct ids", "they belong to no person", orphans);
            section.info(
                "persons",
                TABLE,
                "distinct ids that belong to no person",
                orphans,
            );
        }
    }
    for (table, what) in [
        (
            "posthog_personlessdistinctid",
            "distinct ids without persons",
        ),
        (
            "posthog_featureflaghashkeyoverride",
            "flag values kept over a login",
        ),
    ] {
        if ctx.has_table(table) {
            section.fact(what, ctx.count(table, "true").await?);
        }
    }
    Ok(())
}

/// Work of the source that has not reached the person tables yet. 1.1.
async fn waiting(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let waits = |table, condition, reason| Look {
        table,
        column: "",
        condition,
        severity: Severity::Warning,
        entity: "persons",
        reason,
    };
    let list = [
        waits(
            "lifecycle_op",
            "completed_at IS NULL",
            "merges or deletes of persons are not finished. They must be done before the last copy",
        ),
        waits(
            "person_publish_outbox",
            "true",
            "changes of persons wait to be sent. The queue must be empty before the last copy",
        ),
        waits(
            "person_tombstone_publish_queue",
            "true",
            "deletes of persons wait to be sent. The queue must be empty before the last copy",
        ),
        waits(
            "person_pg_cleanup_queue",
            "true",
            "persons wait to be cleaned up. The queue must be empty before the last copy",
        ),
        waits("posthog_personoverride", "true", OLD_MERGES),
        waits("posthog_flatpersonoverride", "true", OLD_MERGES),
        waits("posthog_pendingpersonoverride", "true", OLD_MERGES),
    ];
    look(ctx, section, &list).await
}

const OLD_MERGES: &str = "rows in an older table of merged persons, which must be applied too";

async fn groups(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    if ctx.has_table("posthog_group") {
        section.fact("groups", ctx.count("posthog_group", "true").await?);
    }
    const TYPES: &str = "posthog_grouptypemapping";
    if ctx.has_table(TYPES) {
        section.fact("group types", ctx.count(TYPES, "true").await?);
        let odd = ctx
            .found(TYPES, "group_type_index NOT BETWEEN 0 AND 4")
            .await?;
        let reason = "group types with an index above 4, which the new instance cannot hold. They would be lost: \
                      remove one that is not used, or accept it";
        section.block("groups", TYPES, reason, odd);
    }
    Ok(())
}

/// Members are data and cannot be calculated again. They are in two places. 1.5.
async fn static_cohorts(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    if !ctx.schema.has("posthog_cohort", "is_static") {
        return Ok(());
    }
    let cohorts: Vec<(i64, i64)> = ctx
        .pg(
            "posthog_cohort",
            "SELECT id::bigint, coalesce(count, 0)::bigint FROM posthog_cohort \
             WHERE is_static AND NOT coalesce(deleted, false) ORDER BY id LIMIT 10000",
        )
        .all()
        .await?;
    section.whole_list("static cohorts", &cohorts, 10_000);
    if cohorts.is_empty() {
        return Ok(());
    }
    let list: Vec<i64> = cohorts.iter().map(|cohort| cohort.0).collect();
    let mut postgres = BTreeMap::new();
    if ctx.has_table("posthog_cohortpeople") {
        let columns = ("cohort_id", "person_id", "bigint");
        let rows = keys(ctx, "posthog_cohortpeople", columns, "true", &list).await;
        let rows = answer(section, "members of static cohorts", rows)?.unwrap_or_default();
        postgres.extend(
            rows.into_iter()
                .map(|(cohort, keys)| (cohort, keys.distinct)),
        );
    }
    #[derive(Deserialize)]
    struct Row {
        cohort: i64,
        members: i64,
    }
    let mut clickhouse = BTreeMap::new();
    if let Some(table) = ctx.schema.clickhouse.data("person_static_cohort") {
        let sql = format!(
            "SELECT cohort_id AS cohort, uniqExact(person_id) AS members FROM {} GROUP BY cohort",
            table.path()
        );
        let rows = ctx.ch(sql).all::<Row>().await;
        let rows = answer(section, "members of static cohorts in ClickHouse", rows)?;
        let rows = rows.unwrap_or_default().into_iter();
        clickhouse.extend(rows.map(|row| (row.cohort, row.members)));
    }
    let mut differ = Vec::new();
    let rows = cohorts.iter().map(|(id, count)| {
        let (a, b) = (postgres.get(id).copied(), clickhouse.get(id).copied());
        let (a, b) = (a.unwrap_or(0), b.unwrap_or(0));
        if a != b {
            differ.push(*id);
        }
        vec![json!(id), json!(a), json!(b), json!(count)]
    });
    let columns = [
        "cohort",
        "in Postgres",
        "in ClickHouse",
        "count at the source",
    ];
    let rows = rows.collect();
    section.table("Members of static cohorts", &columns, rows);
    let reason = "static cohorts with other members in Postgres than in ClickHouse. The copy takes \
                  all of both";
    section.info("cohorts", "", reason, Found::of(differ));
    Ok(())
}

/// Merges that are not written back into events. 3.5.
async fn overrides(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    if let Some(table) = ctx.schema.clickhouse.data("person_overrides") {
        let rows = ctx.rows(section, table);
        section.warn("persons", "person_overrides", OLD_MERGES, rows);
    }
    let Some(table) = ctx.schema.clickhouse.data("person_distinct_id_overrides") else {
        section.info(
            "persons",
            "person_distinct_id_overrides",
            "there is no such table",
            1,
        );
        return Ok(());
    };
    #[derive(Deserialize)]
    struct Row {
        team: i64,
        overrides: i64,
        oldest: String,
    }
    let sql = format!(
        "SELECT team_id AS team, count() AS overrides, toString(min(first)) AS oldest FROM \
         (SELECT team_id, distinct_id, argMax(is_deleted, version) AS gone, \
          min(_timestamp) AS first FROM {} GROUP BY team_id, distinct_id) \
         WHERE gone = 0 GROUP BY team ORDER BY team",
        table.path()
    );
    let rows = answer(section, "merged persons", ctx.ch(sql).all::<Row>().await)?;
    let rows = rows.unwrap_or_default().into_iter();
    let rows = rows.map(|row| vec![json!(row.team), json!(row.overrides), json!(row.oldest)]);
    let columns = ["environment", "distinct ids with another person", "since"];
    section.table(
        "Merges not written back into events",
        &columns,
        rows.collect(),
    );
    Ok(())
}
