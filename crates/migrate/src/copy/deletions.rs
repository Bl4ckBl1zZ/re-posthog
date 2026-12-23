//! What the source has promised to delete, see 1.9 of `docs/compat/migration`. The copy of
//! events leaves it out, with one rule for all rows of `migration_deletions`: an event that
//! arrived until `requested_at` is not copied. Of a person also only events with a
//! `timestamp` until then.

use std::collections::{BTreeMap, HashMap};

use app_persons::PgPersons;
use chrono::{DateTime, TimeZone as _, Utc};
use serde::Deserialize;
use uuid::Uuid;

use super::write::{Notes, Sums};
use super::{Copy, CopyError, gone, persons};
use crate::progress::Severity::Blocker;

pub const ENTITY: &str = "pending_deletions";
const TABLE: &str = "posthog_asyncdeletion";
const PAGE: i64 = 10_000;

type Requests = HashMap<(i64, &'static str, Uuid), DateTime<Utc>>;

/// For single events, which the source deletes whenever they arrived.
fn always() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(9999, 1, 1, 0, 0, 0)
        .single()
        .unwrap_or_default()
}

pub async fn copy(copy: &Copy<'_>) -> Result<(), CopyError> {
    let Some(mut at) = copy.start(ENTITY).await? else {
        return Ok(());
    };
    let teams = persons::teams(copy).await?;
    let mut notes = Notes::default();
    let mut sums = Sums::default();
    let mut all = Requests::new();
    let mut single: Vec<(i64, Uuid, DateTime<Utc>)> = Vec::new();
    if copy.ctx.has_table(TABLE) {
        // Those that were done lately too: the events were mirrored, or copied before.
        let sql = format!(
            "SELECT id::bigint, deletion_type::bigint, team_id::bigint, key::text, created_at \
             FROM {TABLE} WHERE id > $1 AND deletion_type IN (1, 5) \
             AND (delete_verified_at IS NULL OR delete_verified_at > now() - interval '90 days') \
             ORDER BY id LIMIT {PAGE}"
        );
        let mut last = 0;
        loop {
            let query = copy.ctx.pg(TABLE, sql.clone()).bind(last);
            let rows: Vec<(i64, i64, i64, String, DateTime<Utc>)> = query.all().await?;
            let Some(row) = rows.last() else { break };
            last = row.0;
            sums.read += rows.len() as i64;
            for (id, kind, team, key, at) in rows {
                if !teams.contains(&team) {
                    continue;
                }
                let Ok(key) = key.parse::<Uuid>() else {
                    notes.add(Blocker, "", "have a key that is not a uuid", id);
                    continue;
                };
                sums.written += 1;
                if kind == 5 {
                    single.push((team, key, at));
                    all.insert((team, "event", key), always());
                } else {
                    let known = all.entry((team, "person", key)).or_insert(at);
                    *known = at.max(*known);
                }
            }
        }
    }
    if let Some(list) = copy.ctx.schema.clickhouse.data("adhoc_events_deletion") {
        #[derive(Deserialize)]
        struct Row {
            team: i64,
            event: Uuid,
            at: i64,
        }
        let path = list.path();
        let (mut team, mut event) = (0, Uuid::nil());
        loop {
            let sql = format!(
                "SELECT toInt64(team_id) AS team, uuid AS event, \
                 toUnixTimestamp64Micro(max(created_at)) AS at FROM {path} \
                 WHERE (team_id, uuid) > ({{team:Int64}}, {{event:UUID}}) \
                 GROUP BY team_id, uuid HAVING max(is_deleted) = 0 \
                 ORDER BY team_id, uuid LIMIT {PAGE}"
            );
            let query = copy.ctx.ch(sql).param("team", team).param("event", event);
            let rows: Vec<Row> = query.all().await?;
            let Some(row) = rows.last() else { break };
            (team, event) = (row.team, row.event);
            sums.read += rows.len() as i64;
            for row in rows.into_iter().filter(|row| teams.contains(&row.team)) {
                let at = DateTime::from_timestamp_micros(row.at).unwrap_or_default();
                let known = all.entry((row.team, "event", row.event)).or_insert(at);
                *known = at.max(*known);
                sums.written += 1;
            }
        }
    }
    sums.skipped = sums.read - sums.written;

    // As a whole, so that what was taken back at the source is copied again.
    let mut transaction = copy.pool().begin().await?;
    sqlx::query("DELETE FROM migration_deletions WHERE source = $1")
        .bind(copy.target.source())
        .execute(&mut *transaction)
        .await?;
    let rows: Vec<_> = all.iter().collect();
    for part in rows.chunks(PAGE as usize) {
        let mut columns = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for ((team, kind, key), at) in part {
            columns.0.push(*team);
            columns.1.push(*kind);
            columns.2.push(*key);
            columns.3.push(**at);
        }
        sqlx::query(
            "INSERT INTO migration_deletions (source, team_id, kind, key, requested_at) \
             SELECT $1, * FROM unnest($2::bigint[], $3::text[], $4::uuid[], $5::timestamptz[])",
        )
        .bind(copy.target.source())
        .bind(columns.0)
        .bind(columns.1)
        .bind(columns.2)
        .bind(columns.3)
        .execute(&mut *transaction)
        .await?;
    }
    // Our own job deletes those that are here already, from the mirror.
    for part in single.chunks(PAGE as usize) {
        let teams: Vec<i64> = part.iter().map(|(team, ..)| *team).collect();
        let keys: Vec<Uuid> = part.iter().map(|(_, key, _)| *key).collect();
        let times: Vec<DateTime<Utc>> = part.iter().map(|(.., at)| *at).collect();
        sqlx::query(
            "INSERT INTO event_deletions (team_id, event_uuid, requested_at) \
             SELECT * FROM unnest($1::bigint[], $2::uuid[], $3::timestamptz[]) \
             ON CONFLICT DO NOTHING",
        )
        .bind(teams)
        .bind(keys)
        .bind(times)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;

    let store = PgPersons::new(copy.pool().clone());
    let mut of: BTreeMap<i64, Vec<(Uuid, DateTime<Utc>)>> = BTreeMap::new();
    for ((team, kind, key), at) in all {
        if kind == "person" {
            of.entry(team).or_default().push((key, at));
        }
    }
    for (team, requests) in of {
        gone::requested(copy, &store, team, &requests, &mut notes).await?;
    }
    copy.save(&mut at, None, sums, notes).await?;
    copy.end(ENTITY).await
}
