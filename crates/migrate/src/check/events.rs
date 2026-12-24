//! Events in ClickHouse: how many, duplicates, bad dates, and which table is live.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::instance::EVENT_KEY;
use super::{CheckError, Ctx, answer};
use crate::report::{Found, Section};
use crate::schema::ChTable;
use crate::source::{ReadOnlyClickHouse, SourceError};

/// A query looks at whole partitions, together up to about this many rows. Only one
/// partition can be larger.
pub const ROWS_PER_QUERY: u64 = 5_000_000;
/// Rows whose JSON is read, per environment and month.
const JSON_SAMPLE: u32 = 5000;
const ESTIMATE: &str = "The number is an estimate from a sample";

/// Partitions that one query reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub partitions: Vec<String>,
    pub rows: u64,
}

fn batches(partitions: Vec<(String, u64)>) -> Vec<Batch> {
    let mut out: Vec<Batch> = Vec::new();
    for (id, rows) in partitions {
        match out.last_mut() {
            Some(last) if last.rows + rows <= ROWS_PER_QUERY && last.partitions.len() < 100 => {
                last.partitions.push(id);
                last.rows += rows;
            }
            _ => out.push(Batch {
                partitions: vec![id],
                rows,
            }),
        }
    }
    out
}

impl Batch {
    /// Name of this part in the progress table.
    pub fn name(&self) -> String {
        let first = self.partitions.first().map_or("", String::as_str);
        let last = self.partitions.last().map_or("", String::as_str);
        format!("{first}-{last}")
    }
}

/// The partitions of a table in groups, from its catalog.
pub async fn partitions(ctx: &Ctx<'_>, table: &ChTable) -> Result<Vec<Batch>, SourceError> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        rows: u64,
    }
    let rows: Vec<Row> = ctx
        .ch(
            "SELECT partition_id AS id, sum(rows) AS rows FROM system.parts WHERE active \
             AND database = {database:String} AND table = {table:String} \
             GROUP BY id ORDER BY id",
        )
        .param("database", &table.database)
        .param("table", &table.name)
        .all()
        .await?;
    Ok(batches(
        rows.into_iter().map(|row| (row.id, row.rows)).collect(),
    ))
}

/// When a row arrived. Old rows and versions have no `inserted_at`.
pub fn arrival(events: &ChTable) -> &'static str {
    if events.has("inserted_at") {
        "coalesce(inserted_at, toDateTime64(_timestamp, 6, 'UTC'))"
    } else {
        "toDateTime64(_timestamp, 6, 'UTC')"
    }
}

/// One environment and month of the time of the event.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Month {
    pub team: i64,
    pub month: u32,
    pub rows: i64,
    last_day: String,
    newest: String,
    too_old: i64,
    future: i64,
    wraps: i64,
    no_person: i64,
    personless: i64,
    deleted: i64,
}

/// Months of all events. Saved, so later checks do not ask again.
pub async fn months(ctx: &Ctx<'_>) -> Result<Vec<Month>, CheckError> {
    let Some(events) = ctx.schema.clickhouse.data("events") else {
        return Ok(Vec::new());
    };
    let arrival = arrival(events);
    let personless = if events.has("person_mode") {
        "countIf(toString(person_mode) = 'propertyless')"
    } else {
        "toUInt64(0)"
    };
    let deleted = if events.has("is_deleted") {
        "countIf(is_deleted)"
    } else {
        "toUInt64(0)"
    };
    let mut all: BTreeMap<(i64, u32), Month> = BTreeMap::new();
    let batches = partitions(ctx, events).await?;
    for (n, batch) in batches.iter().enumerate() {
        let sql = format!(
            "SELECT team_id AS team, toYYYYMM(timestamp) AS month, count() AS rows, \
             toString(toDate(max(timestamp))) AS last_day, toString(max({arrival})) AS newest, \
             countIf(timestamp < toDateTime64('2010-01-01 00:00:00', 6, 'UTC')) AS too_old, \
             countIf(timestamp > {arrival} + INTERVAL 1 DAY) AS future, \
             countIf(timestamp < toDateTime64('1970-01-01 00:00:00', 6, 'UTC') \
               OR timestamp >= toDateTime64('2149-06-07 00:00:00', 6, 'UTC')) AS wraps, \
             countIf(person_id = toUUID('00000000-0000-0000-0000-000000000000')) AS no_person, \
             {personless} AS personless, {deleted} AS deleted \
             FROM {} WHERE _partition_id IN {{partitions:Array(String)}} GROUP BY team, month",
            events.path()
        );
        if batches.len() > 1 {
            ctx.say(&format!("  events, part {} of {}", n + 1, batches.len()));
        }
        let query = ctx
            .ch(sql)
            .param_array("partitions", batch.partitions.clone());
        let name = format!("events/{}", batch.name());
        for row in ctx.part::<Vec<Month>>(&name, query.all()).await? {
            match all.entry((row.team, row.month)) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(row);
                }
                // Another partition key than one per month.
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let old = entry.get_mut();
                    old.rows += row.rows;
                    old.too_old += row.too_old;
                    old.future += row.future;
                    old.wraps += row.wraps;
                    old.no_person += row.no_person;
                    old.personless += row.personless;
                    old.deleted += row.deleted;
                    old.newest = std::mem::take(&mut old.newest).max(row.newest);
                    old.last_day = std::mem::take(&mut old.last_day).max(row.last_day);
                }
            }
        }
    }
    Ok(all.into_values().collect())
}

pub const NO_EVENTS: &str = "there is no events table that we can read. Is it the right database, and \
                             may the login read it?";

pub async fn events(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let Some(table) = ctx.schema.clickhouse.data("events") else {
        section.block("events", "", NO_EVENTS, 1);
        return Ok(());
    };
    which_table(ctx, section, table).await?;
    unfinished(ctx, section, table).await?;
    let Some(months) = answer(section, "events per month", months(ctx).await)? else {
        return Ok(());
    };
    let sum = |get: fn(&Month) -> i64| months.iter().map(get).sum::<i64>();
    // Which events they are is not known, but where: others elsewhere are a new question.
    let found = |get: fn(&Month) -> i64| {
        let places = months.iter().filter(|m| get(m) > 0);
        Found::about(sum(get), places.map(|m| format!("{}/{}", m.team, m.month)))
    };
    section.fact("rows", sum(|m| m.rows));
    section.fact("events without persons (personless)", sum(|m| m.personless));
    section.fact(
        "newest arrival (UTC)",
        months.iter().map(|m| m.newest.clone()).max(),
    );
    let rows = months
        .iter()
        .map(|m| vec![json!(m.team), json!(month_name(m.month)), json!(m.rows)]);
    section.table("Events", &["environment", "month", "rows"], rows.collect());
    let reason =
        "events from before 2010, from clocks that were wrong. They are copied as they are";
    section.info("events", "", reason, found(|m| m.too_old));
    let reason = "events dated more than a day after they arrived. They are copied as they are";
    section.info("events", "", reason, found(|m| m.future));
    let reason = "events outside 1970 to 2149, whose day wraps around in the key. They are copied \
                  by that day";
    section.info("events", "", reason, found(|m| m.wraps));
    let reason = "events without a stored person. It is looked up by distinct id";
    section.info("events", "", reason, found(|m| m.no_person));
    let deleted = sum(|m| m.deleted);
    section.skip("events", "marked as deleted at the source", deleted);
    strangers(ctx, section, &months).await?;
    left_out(ctx, section, table).await?;
    places(ctx, section, table).await?;
    duplicates(ctx, section, table, sum(|m| m.rows)).await?;
    invalid_json(ctx, section, table, &months).await
}

fn month_name(month: u32) -> String {
    format!("{:04}-{:02}", month / 100, month % 100)
}

/// Events that the user does not want.
async fn left_out(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
) -> Result<(), CheckError> {
    #[derive(Deserialize)]
    struct Row {
        team: i64,
        name: String,
        count: i64,
    }
    let names = &ctx.config.left_out_events;
    if names.is_empty() {
        return Ok(());
    }
    let mut found: BTreeMap<(String, i64), i64> = BTreeMap::new();
    for batch in partitions(ctx, events).await? {
        let sql = format!(
            "SELECT team_id AS team, event AS name, toInt64(count()) AS count FROM {} \
             WHERE _partition_id IN {{partitions:Array(String)}} \
             AND event IN {{names:Array(String)}} GROUP BY team, name",
            events.path()
        );
        let query = ctx.ch(sql).param_array("partitions", batch.partitions);
        let query = query.param_array("names", names.iter().cloned());
        let rows = answer(
            section,
            "events that are left out",
            query.all::<Row>().await,
        )?;
        let Some(rows) = rows else { return Ok(()) };
        for row in rows {
            *found.entry((row.name, row.team)).or_default() += row.count;
        }
    }
    for name in names {
        if !found.keys().any(|(known, _)| known == name) {
            let reason = "is a name in MIGRATE_LEAVE_OUT_EVENTS that no event has. Look at the \
                          spelling: events with another name are copied";
            section.warn("events", name, reason, 1);
        }
    }
    let all: i64 = found.values().sum();
    // Of repeated rows `copy` and `verify` count one.
    section.fact("rows that are left out on the user's order", all);
    section.skip("events", crate::left_out::REASON, all);
    for ((name, team), count) in found {
        let item = format!("environment {team}, {name}");
        section.info("events", &item, crate::left_out::REASON, count);
    }
    Ok(())
}

/// Whether new events will know as much about their place as those of the source do.
async fn places(ctx: &Ctx<'_>, section: &mut Section, events: &ChTable) -> Result<(), CheckError> {
    const NAMES: [(&str, &str); 3] = [
        ("country", "$geoip_country_code"),
        ("city", "$geoip_city_name"),
        ("region code", "$geoip_subdivision_1_code"),
    ];
    #[derive(Deserialize)]
    struct Row {
        found: Vec<i64>,
    }
    let counts = NAMES.map(|(_, name)| format!("toInt64(countIf(JSONHas(properties, '{name}')))"));
    let sql = format!(
        "SELECT [{}] AS found FROM (SELECT properties FROM {} \
         WHERE timestamp > now() - INTERVAL 30 DAY LIMIT 100000)",
        counts.join(", "),
        events.path()
    );
    let row = answer(
        section,
        "places of new events",
        ctx.ch(sql).one::<Row>().await,
    )?;
    let Some(row) = row else { return Ok(()) };
    let there: Vec<_> = { NAMES.iter().zip(&row.found) }
        .filter(|(_, count)| **count > 0)
        .map(|(name, _)| *name)
        .collect();
    let titles = |list: &[(&str, &str)]| {
        let list: Vec<&str> = list.iter().map(|(title, _)| *title).collect();
        if list.is_empty() {
            "nothing".to_owned()
        } else {
            list.join(", ")
        }
    };
    section.fact("new events at the source have", titles(&there));
    let Some(target) = &ctx.config.target else {
        return Ok(());
    };
    let file = target.geoip_database.as_deref();
    let here = file.and_then(app_ingest::names_in).unwrap_or_default();
    let known: Vec<_> = { NAMES.iter().copied() }
        .filter(|(_, name)| here.contains(*name))
        .collect();
    section.fact("the location file here has", titles(&known));
    let missing: Vec<_> = { there.into_iter() }
        .filter(|name| !known.contains(name))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let reason = if known.is_empty() {
        "that new events have at the source will be missing here, since there is no location file \
         that can be read. Set GEOIP_DATABASE before the clients send here: docs/install.md, \
         Countries and cities"
    } else {
        "that new events have at the source will be missing here: the location file does not have \
         it. That of the old instance does: docs/move-runbook.md, step 2"
    };
    section.warn("events", &titles(&missing), reason, 1);
    Ok(())
}

/// Events of environments that Postgres does not know. Nobody can see them at the
/// source, but they are there.
async fn strangers(
    ctx: &Ctx<'_>,
    section: &mut Section,
    months: &[Month],
) -> Result<(), CheckError> {
    let teams: Vec<(i64,)> = ctx
        .pg("posthog_team", "SELECT id::bigint FROM posthog_team")
        .all()
        .await?;
    let teams: BTreeSet<i64> = teams.into_iter().map(|team| team.0).collect();
    let mut unknown: BTreeMap<i64, i64> = BTreeMap::new();
    for month in months.iter().filter(|month| !teams.contains(&month.team)) {
        *unknown.entry(month.team).or_default() += month.rows;
    }
    for (team, rows) in unknown {
        let reason = "events of an environment that no longer exists. They are not copied";
        section.warn("events", &format!("environment {team}"), reason, rows);
        section.skip("events", "their environment no longer exists", rows);
    }
    Ok(())
}

/// Newer versions also write to `events_json`, which loses information. If only that
/// one gets new events, a copy of `events` would miss them.
async fn which_table(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
) -> Result<(), CheckError> {
    let Some(json) = ctx.schema.clickhouse.data("events_json") else {
        return Ok(());
    };
    #[derive(Deserialize)]
    struct Row {
        newest: String,
        micros: i64,
    }
    let mut newest = Vec::new();
    for table in [events, json] {
        let sql = format!(
            "SELECT toString(max({arrival})) AS newest, \
             toUnixTimestamp64Micro(max({arrival})) AS micros FROM {}",
            table.path(),
            arrival = arrival(table)
        );
        let row = ctx.ch(sql).one::<Row>().await;
        let Some(row) = answer(section, &table.name, row)? else {
            return Ok(());
        };
        section.fact(format!("newest row in {}", table.name), row.newest);
        newest.push(row.micros);
    }
    // Both get the same events within a moment.
    const HOUR: i64 = 3_600_000_000;
    let reason = "new events are only written to events_json, which loses information. History \
                  and new events are in two tables, and those of events_json would be missing. Let \
                  the source write to its old table again first";
    section.block(
        "events",
        &json.name,
        reason,
        i64::from(newest[1] > newest[0] + HOUR),
    );
    Ok(())
}

async fn unfinished(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
) -> Result<(), CheckError> {
    #[derive(Deserialize)]
    struct Row {
        count: i64,
    }
    for (table, condition, reason) in [
        (
            "mutations",
            "NOT is_done",
            "changes or deletes are still running on this table. They must finish before the copy",
        ),
        (
            "detached_parts",
            "true",
            "parts of the table are detached, so their events cannot be read. Attach or remove them",
        ),
    ] {
        let sql = format!(
            "SELECT count() AS count FROM system.{table} WHERE {condition} \
             AND database = {{database:String}} AND table = {{table:String}}"
        );
        let query = ctx
            .ch(sql)
            .param("database", &events.database)
            .param("table", &events.name);
        if let Some(row) = answer(section, table, query.one::<Row>().await)? {
            section.warn("events", &events.name, reason, row.count);
        }
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Keys {
    pub team: i64,
    pub keys: i64,
    pub rows: i64,
}

/// Rows with the same key are versions of one event. The same uuid with another day,
/// name or distinct id is another event, also for PostHog. 3.4.
async fn duplicates(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
    total: i64,
) -> Result<(), CheckError> {
    let mut all: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    let batches = partitions(ctx, events).await?;
    for (n, batch) in batches.iter().enumerate() {
        if batches.len() > 1 {
            ctx.say(&format!(
                "  duplicates, part {} of {}",
                n + 1,
                batches.len()
            ));
        }
        let name = format!("duplicates/{}", batch.name());
        let rows = ctx.part(&name, count_keys(ctx, events, batch)).await;
        let Some(rows) = answer(section, &format!("duplicates in {}", batch.name()), rows)? else {
            continue;
        };
        for row in rows {
            let sum = all.entry(row.team).or_default();
            sum.0 += row.keys;
            sum.1 += row.rows;
        }
    }
    let rows = all
        .iter()
        .map(|(team, (keys, rows))| vec![json!(team), json!(keys), json!(rows - keys)]);
    let columns = ["environment", "distinct events", "older versions of them"];
    section.table("Duplicates", &columns, rows.collect());
    let older: i64 = all.values().map(|(keys, rows)| rows - keys).sum();
    section.skip("events", "older versions of the same event", older);

    // One look at a part of all uuids, so that events of different months meet.
    let part = (total / 1_000_000).max(1);
    #[derive(Deserialize)]
    struct Row {
        uuids: i64,
        extra: i64,
    }
    let sql = format!(
        "SELECT count() AS uuids, toInt64(sum(events - 1)) AS extra FROM \
         (SELECT uniqExact(toDate(timestamp), event, distinct_id) AS events FROM {} \
          WHERE cityHash64(uuid) % {{part:UInt64}} = 0 GROUP BY team_id, uuid HAVING events > 1)",
        events.path()
    );
    let row = ctx.ch(sql).param("part", part).one::<Row>().await;
    if let Some(row) = answer(section, "uuids used by several events", row)? {
        let reason = "events that share their uuid with another event of another day, name or \
                      distinct id. They count as events of their own, and all are copied";
        if part > 1 {
            let sample = format!("about {} (from 1 of {part} uuids)", row.uuids * part);
            section.fact("uuids used by several events", sample);
            let reason = format!("{reason}. {ESTIMATE}");
            section.info("events", "", &reason, row.extra * part);
        } else {
            section.fact("uuids used by several events", row.uuids);
            section.info("events", "", reason, row.extra);
        }
    }
    Ok(())
}

/// Counts keys in the order of the table, which needs little memory. If that is still
/// too much for one query, in eight parts by distinct id.
async fn count_keys(
    ctx: &Ctx<'_>,
    events: &ChTable,
    batch: &Batch,
) -> Result<Vec<Keys>, SourceError> {
    let source = &ctx.source.clickhouse;
    match count_keys_in(source, events, batch, 1).await {
        Err(error) if error.is_limit() => count_keys_in(source, events, batch, 8).await,
        result => result,
    }
}

/// The number of `parts` must not change the sums.
pub async fn count_keys_in(
    source: &ReadOnlyClickHouse,
    events: &ChTable,
    batch: &Batch,
    parts: u64,
) -> Result<Vec<Keys>, SourceError> {
    let mut all = Vec::new();
    for part in 0..parts {
        let sql = format!(
            "SELECT team_id AS team, count() AS keys, toInt64(sum(n)) AS rows FROM \
             (SELECT team_id, count() AS n FROM {} \
              WHERE _partition_id IN {{partitions:Array(String)}} \
              AND cityHash64(distinct_id) % {{parts:UInt64}} = {{part:UInt64}} \
              GROUP BY {EVENT_KEY}) GROUP BY team",
            events.path()
        );
        let query = source
            .query(sql)
            .param_array("partitions", batch.partitions.clone())
            .param("parts", parts)
            .param("part", part)
            .setting("optimize_aggregation_in_order", 1);
        all.extend(query.all::<Keys>().await?);
    }
    Ok(all)
}

/// What `found` in a sample of `looked_at` rows means for all rows.
fn scaled(found: i64, looked_at: i64, all: i64) -> i64 {
    let share = i128::from(found) * i128::from(all) / i128::from(looked_at.max(1));
    i64::try_from(share).unwrap_or(i64::MAX).max(found)
}

/// JSON is the largest part of the events, so this reads only a sample: the last day
/// of the newest months of each environment. The copy keeps such rows as they are.
async fn invalid_json(
    ctx: &Ctx<'_>,
    section: &mut Section,
    events: &ChTable,
    months: &[Month],
) -> Result<(), CheckError> {
    #[derive(Deserialize)]
    struct Row {
        rows: i64,
        broken: i64,
    }
    let mut by_team: BTreeMap<i64, Vec<&Month>> = BTreeMap::new();
    for month in months {
        by_team.entry(month.team).or_default().push(month);
    }
    let mut teams: Vec<_> = by_team.into_iter().collect();
    teams.sort_by_key(|(_, months)| std::cmp::Reverse(months.iter().map(|m| m.rows).sum::<i64>()));
    let (mut rows, mut broken, mut looked_at, mut whole) = (0, 0, 0, true);
    for (team, mut months) in teams.into_iter().take(20) {
        months.reverse();
        for month in months.into_iter().take(6) {
            let sql = format!(
                "SELECT count() AS rows, countIf(NOT isValidJSON(properties)) AS broken FROM \
                 (SELECT properties FROM {} WHERE team_id = {{team:Int64}} \
                  AND toDate(timestamp) = {{day:Date}} LIMIT {JSON_SAMPLE})",
                events.path()
            );
            let query = ctx
                .ch(sql)
                .param("team", team)
                .param("day", &month.last_day);
            let Some(row) = answer(section, "sample of JSON", query.one::<Row>().await)? else {
                return Ok(());
            };
            rows += row.rows;
            looked_at += 1;
            whole &= row.rows >= month.rows;
            broken += scaled(row.broken, row.rows, month.rows);
        }
    }
    section.fact("events whose JSON was looked at (sample)", rows);
    let seen = format!("{looked_at} of {}", months.len());
    section.fact("environments and months of this sample", seen);
    let reason = "events whose properties are not valid JSON. They are kept as they are";
    if whole && looked_at == months.len() {
        section.info("events", "", reason, broken);
    } else {
        section.info("events", "", &format!("{reason}. {ESTIMATE}"), broken);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_stands_for_all_rows() {
        assert_eq!(scaled(5, 5000, 1_000_000), 1000);
        assert_eq!(scaled(1, 5000, 100), 1, "never less than was found");
        assert_eq!(scaled(0, 0, 100), 0);
    }

    #[test]
    fn a_query_reads_a_limited_number_of_rows() {
        let list = [
            ("a", 1),
            ("b", ROWS_PER_QUERY - 1),
            ("c", 1),
            ("d", 9 * ROWS_PER_QUERY),
            ("e", 5),
        ];
        let list = list.map(|(id, rows)| (id.to_owned(), rows)).to_vec();
        let batches = batches(list);
        let ids: Vec<_> = batches
            .iter()
            .map(|batch| batch.partitions.concat())
            .collect();
        assert_eq!(ids, ["ab", "c", "d", "e"]);
        assert_eq!(batches[0].name(), "a-b");
    }
}
