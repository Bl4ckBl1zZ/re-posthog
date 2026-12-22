//! Persons, distinct ids, groups and static cohorts. Postgres is the truth.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;

use super::{CheckError, Ctx, answer};
use crate::report::{Found, Section};
use crate::source::ident;

pub async fn persons(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let name = ctx.schema.person_table.as_str();
    let Some(table) = ctx.schema.postgres(name) else {
        section.block("persons", name, "there is no person table", 1);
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

    // In the order of the index on (team_id, uuid), so nothing is sorted on disk.
    let sql = format!(
        "SELECT count(*) FROM (SELECT 1 FROM {person} WHERE {live} GROUP BY team_id, uuid \
         HAVING count(*) > 1) t"
    );
    let twins = ctx.pg(name, sql).scalar::<i64>().await;
    if let Some(twins) = answer(section, "persons with the same uuid", twins)? {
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
        let live = live.replace("is_deleted", "p.is_deleted");
        let sql = format!(
            "SELECT count(*) FROM {TABLE} d WHERE {own_live} AND NOT EXISTS (SELECT 1 FROM \
             {person} p WHERE p.team_id = d.team_id AND p.id = d.person_id AND {live})"
        );
        let orphans = ctx.pg(TABLE, sql).scalar::<i64>().await;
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
    for (table, condition, reason) in [
        (
            "lifecycle_op",
            "completed_at IS NULL",
            "merges or deletes of persons are not finished. They must be done before the last copy",
        ),
        (
            "person_publish_outbox",
            "true",
            "changes of persons wait to be sent. The queue must be empty before the last copy",
        ),
        (
            "person_tombstone_publish_queue",
            "true",
            "deletes of persons wait to be sent. The queue must be empty before the last copy",
        ),
        (
            "person_pg_cleanup_queue",
            "true",
            "persons wait to be cleaned up. The queue must be empty before the last copy",
        ),
    ] {
        if ctx.has_table(table) {
            section.warn("persons", table, reason, ctx.found(table, condition).await?);
        }
    }
    Ok(())
}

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
        let reason = "group types with an index above 4, which the new instance cannot hold";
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
        let sql = "SELECT cohort_id::bigint, count(DISTINCT person_id) FROM posthog_cohortpeople \
                   WHERE cohort_id = ANY($1) GROUP BY 1";
        let rows = ctx
            .pg("posthog_cohortpeople", sql)
            .bind(list.clone())
            .all::<(i64, i64)>()
            .await;
        postgres.extend(answer(section, "members of static cohorts", rows)?.unwrap_or_default());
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
    let reason = "rows in an older table of merged persons, which must be applied too";
    if let Some(table) = ctx.schema.clickhouse.data("person_overrides") {
        let rows = ctx.rows(section, table);
        section.warn("persons", "person_overrides", reason, rows);
    }
    for table in [
        "posthog_personoverride",
        "posthog_flatpersonoverride",
        "posthog_pendingpersonoverride",
    ] {
        if ctx.has_table(table) {
            section.warn("persons", table, reason, ctx.found(table, "true").await?);
        }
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
