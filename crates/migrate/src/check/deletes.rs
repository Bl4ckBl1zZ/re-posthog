//! Deletes that the source has not done yet. Ignoring them brings back what a user
//! asked to erase; applying them too widely loses data. The rules are in 1.9.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{CheckError, Ctx, answer};
use crate::report::{Found, Section};
use crate::schema::ChTable;

/// Requests that one query looks for, and how many queries at most: each one reads
/// one column of all events.
const PER_QUERY: usize = 500;
const MOST_QUERIES: usize = 40;

/// Open requests of one environment: key and time in microseconds.
type Requests = BTreeMap<i64, Vec<(String, i64)>>;

pub async fn deletes(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let (persons, events) = async_deletions(ctx, section).await?;
    if let Some(table) = ctx.schema.clickhouse.data("events") {
        by_person(ctx, section, table, persons).await?;
        by_event(ctx, section, table, events).await?;
        by_list(ctx, section, table).await?;
    }
    const REQUESTS: &str = "posthog_datadeletionrequest";
    if ctx.has_table(REQUESTS) {
        let open = "status NOT IN ('completed', 'draft')";
        let reason = "requests to delete data that are not finished. Finish or withdraw them \
                      first: a copy would bring that data back";
        section.block(
            "deletes",
            REQUESTS,
            reason,
            ctx.found(REQUESTS, open).await?,
        );
    }
    Ok(())
}

async fn async_deletions(
    ctx: &Ctx<'_>,
    section: &mut Section,
) -> Result<(Requests, Requests), CheckError> {
    const TABLE: &str = "posthog_asyncdeletion";
    let (mut persons, mut events) = (Requests::new(), Requests::new());
    if !ctx.has_table(TABLE) {
        section.fact("open deletes", "the source has no table for them");
        return Ok((persons, events));
    }
    let sql = "SELECT deletion_type::bigint, count(*), min(created_at)::text \
               FROM posthog_asyncdeletion WHERE delete_verified_at IS NULL GROUP BY 1 ORDER BY 1";
    let kinds: Vec<(i64, i64, String)> = ctx.pg(TABLE, sql).all().await?;
    let name = |kind| match kind {
        0 => "whole environment",
        1 => "person",
        2 => "group",
        3 | 4 => "members of a cohort",
        5 => "event",
        _ => "unknown",
    };
    let open = |kinds: &str| format!("delete_verified_at IS NULL AND deletion_type {kinds}");
    let reason = "open deletes of groups, which the source ignores. Their events are copied, as \
                  they are still at the source. Delete them there first if they must go";
    section.warn(
        "deletes",
        TABLE,
        reason,
        ctx.found(TABLE, &open("= 2")).await?,
    );
    let odd = ctx.found(TABLE, &open("NOT IN (0, 1, 2, 3, 4, 5)")).await?;
    let reason = "open deletes of an unknown kind. What they ask for is still at the source, and \
                  is copied";
    section.warn("deletes", TABLE, reason, odd);
    let rows = kinds
        .iter()
        .map(|(kind, count, oldest)| vec![json!(name(*kind)), json!(count), json!(oldest)]);
    let columns = ["what", "open requests", "oldest"];
    section.table("Deletes that are not done", &columns, rows.collect());

    let sql = "SELECT DISTINCT team_id::bigint FROM posthog_asyncdeletion \
               WHERE delete_verified_at IS NULL AND deletion_type = 0 ORDER BY 1";
    let teams: Vec<(i64,)> = ctx.pg(TABLE, sql).all().await?;
    let months = answer(
        section,
        "events of deleted environments",
        super::events::months(ctx).await,
    )?;
    for (team,) in teams {
        let of_team = months.iter().flatten().filter(|month| month.team == team);
        let rows = of_team.map(|month| month.rows).sum();
        section.skip("events", "their environment is being deleted", rows);
        let reason = "is being deleted at the source. Nothing of it is copied";
        section.warn("deletes", &format!("environment {team}"), reason, 1);
    }
    // The newest first: they are most likely still to be done.
    let limit = PER_QUERY * MOST_QUERIES;
    for (kind, requests) in [(1_i16, &mut persons), (5, &mut events)] {
        let sql = format!(
            "SELECT team_id::bigint, key::text, \
             (extract(epoch FROM max(created_at)) * 1000000)::bigint AS at \
             FROM posthog_asyncdeletion WHERE delete_verified_at IS NULL AND deletion_type = $1 \
             GROUP BY 1, 2 ORDER BY at DESC LIMIT {limit}"
        );
        let rows: Vec<(i64, String, i64)> = ctx.pg(TABLE, sql).bind(kind).all().await?;
        let mut invalid = Vec::new();
        let what = if kind == 1 { "persons" } else { "events" };
        section.whole_list(&format!("open deletes of {what}"), &rows, limit);
        for (team, key, at) in rows {
            if Uuid::parse_str(&key).is_ok() {
                requests.entry(team).or_default().push((key, at));
            } else {
                invalid.push(key);
            }
        }
        let reason = "open deletes whose key is not a uuid, so nobody knows what they mean. The \
                      source never does them either. Delete it there first if something must go";
        section.warn("deletes", TABLE, reason, Found::of(invalid));
    }
    Ok((persons, events))
}

fn arrived_before(events: &ChTable, limit: &str) -> String {
    if events.has("inserted_at") {
        format!("(inserted_at IS NULL OR inserted_at <= {limit})")
    } else {
        format!("_timestamp <= {limit}")
    }
}

/// Text such as `[1,2]`.
fn numbers(list: impl Iterator<Item = i64>) -> String {
    let list: Vec<String> = list.map(|number| number.to_string()).collect();
    format!("[{}]", list.join(","))
}

#[derive(Deserialize)]
struct Matches {
    count: i64,
}

async fn by_person(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
    requests: Requests,
) -> Result<(), CheckError> {
    // Request time that belongs to a key.
    const AT: &str = "fromUnixTimestamp64Micro(arrayElement({times:Array(Int64)}, \
                      indexOf({keys:Array(UUID)}, KEY)), 'UTC')";
    let (mut total, mut unsure) = (0, 0);
    for (team, list) in &requests {
        for chunk in list.chunks(PER_QUERY) {
            let keys = || chunk.iter().map(|request| request.0.clone());
            let times = numbers(chunk.iter().map(|request| request.1));
            let at = AT.replace("KEY", "person_id");
            let sql = format!(
                "SELECT count() AS count FROM {} WHERE team_id = {{team:Int64}} \
                 AND person_id IN (SELECT arrayJoin({{keys:Array(UUID)}})) \
                 AND timestamp <= {at} AND {}",
                events.path(),
                arrived_before(events, &at)
            );
            let query = ctx
                .ch(sql)
                .param("team", team)
                .param_array("keys", keys())
                .param("times", &times);
            if let Some(row) = answer(
                section,
                "events of deleted persons",
                query.one::<Matches>().await,
            )? {
                total += row.count;
            }
            let Some(overrides) = ctx.schema.clickhouse.data("person_distinct_id_overrides") else {
                continue;
            };
            // Ids that were merged into a deleted person before the request. If only a
            // newer merge is left, the event is kept, and counted as unsure.
            let sql = format!(
                "SELECT countIf(before = key) AS count, countIf(before != key) AS unsure FROM {} AS e \
                 INNER JOIN (SELECT distinct_id AS id, request.1 AS key, \
                   fromUnixTimestamp64Micro(request.2, 'UTC') AS at, \
                   argMaxIf(person_id, version, _timestamp <= at) AS before, \
                   argMax(person_id, version) AS now, countIf(_timestamp <= at) AS known \
                   FROM {overrides} ARRAY JOIN \
                   arrayZip({{keys:Array(UUID)}}, {{times:Array(Int64)}}) AS request \
                   WHERE team_id = {{team:Int64}} AND distinct_id IN (SELECT distinct_id FROM \
                   {overrides} WHERE team_id = {{team:Int64}} \
                   AND person_id IN (SELECT arrayJoin({{keys:Array(UUID)}}))) \
                   GROUP BY id, request HAVING before = key OR (known = 0 AND now = key)) AS o \
                 ON e.distinct_id = o.id WHERE e.team_id = {{team:Int64}} \
                 AND e.person_id != o.key AND e.timestamp <= o.at AND {}",
                events.path(),
                arrived_before(events, "o.at"),
                overrides = overrides.path(),
            );
            #[derive(Deserialize)]
            struct Row {
                count: i64,
                unsure: i64,
            }
            let query = ctx
                .ch(sql)
                .param("team", team)
                .param_array("keys", keys())
                .param("times", &times);
            let question = "events of persons merged into deleted ones";
            if let Some(row) = answer(section, question, query.one::<Row>().await)? {
                total += row.count;
                unsure += row.unsure;
            }
        }
    }
    section.skip("events", "their person was deleted", total);
    let reason = "events that belong to a deleted person only by a merge after the request. An \
                  older merge may be lost, so they are kept";
    section.info("deletes", "persons", reason, unsure);
    Ok(())
}

async fn by_event(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
    requests: Requests,
) -> Result<(), CheckError> {
    let mut total = 0;
    for (team, list) in &requests {
        for chunk in list.chunks(PER_QUERY) {
            let sql = format!(
                "SELECT count() AS count FROM {} WHERE team_id = {{team:Int64}} \
                 AND uuid IN (SELECT arrayJoin({{keys:Array(UUID)}}))",
                events.path()
            );
            let keys = chunk.iter().map(|request| request.0.clone());
            let query = ctx.ch(sql).param("team", team).param_array("keys", keys);
            if let Some(row) = answer(section, "deleted events", query.one::<Matches>().await)? {
                total += row.count;
            }
        }
    }
    section.skip("events", "deleted one by one", total);
    Ok(())
}

/// `adhoc_events_deletion` in ClickHouse.
async fn by_list(ctx: &Ctx<'_>, section: &mut Section, events: &ChTable) -> Result<(), CheckError> {
    let Some(list) = ctx.schema.clickhouse.data("adhoc_events_deletion") else {
        return Ok(());
    };
    let open = format!(
        "SELECT team_id, uuid, max(created_at) AS at FROM {} \
         GROUP BY team_id, uuid HAVING max(is_deleted) = 0",
        list.path()
    );
    let count = ctx
        .ch(format!("SELECT count() AS count FROM ({open})"))
        .one::<Matches>()
        .await;
    let Some(count) = answer(section, "adhoc_events_deletion", count)? else {
        return Ok(());
    };
    section.fact("open deletes in adhoc_events_deletion", count.count);
    if count.count == 0 {
        return Ok(());
    }
    let sql = format!(
        "SELECT count() AS count FROM {} AS e INNER JOIN ({open}) AS d \
         ON e.team_id = d.team_id AND e.uuid = d.uuid WHERE {}",
        events.path(),
        arrived_before(events, "d.at")
    );
    let row = ctx.ch(sql).one::<Matches>().await;
    if let Some(row) = answer(section, "events in adhoc_events_deletion", row)? {
        section.skip("events", "deleted with adhoc_events_deletion", row.count);
    }
    Ok(())
}
