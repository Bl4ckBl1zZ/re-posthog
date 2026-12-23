//! What happened to persons at the source since an earlier copy: other properties, deletes,
//! and distinct ids that went to somebody else. `migration_persons` has what was copied.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use app_core::ids::TeamId;
use app_core::persons::{ImportedPerson, PersonStore as _, Properties};
use app_jobs::PgQueue;
use app_persons::PgPersons;
use app_persons::sync::{Revision, fingerprint};
use chrono::{DateTime, TimeDelta, Utc};
use uuid::Uuid;

use super::persons::stored;
use super::write::Notes;
use super::{Copy, CopyError};
use crate::progress::Severity::{Blocker, Info};
use crate::source::ident;

/// So many can go without a question.
const FEW: usize = 100;

const BOTH: &str = "have a property that changed on both sides since the last copy. The value \
                    here stays";
const REPLACED: &str = "have a property that changed on both sides. The clients were back at the old \
                        instance, so its value counts";

pub fn both(copy: &Copy<'_>) -> &'static str {
    if copy.returned { REPLACED } else { BOTH }
}

/// Those of these persons that are alive at the source, with the time they were made.
async fn live(
    copy: &Copy<'_>,
    team: i64,
    uuids: &[Uuid],
) -> Result<HashMap<Uuid, DateTime<Utc>>, CopyError> {
    if uuids.is_empty() {
        return Ok(HashMap::new());
    }
    let schema = &copy.ctx.schema;
    let table = &schema.person_table;
    let only = if schema.has(table, "is_deleted") {
        "AND NOT is_deleted"
    } else {
        ""
    };
    let sql = format!(
        "SELECT uuid, created_at FROM {} WHERE team_id = $1 AND uuid = ANY($2) {only}",
        ident(table)
    );
    let query = copy.ctx.source.persons.query(sql).bind(team);
    let rows: Vec<(Uuid, DateTime<Utc>)> = query.bind(uuids.to_vec()).all().await?;
    Ok(rows.into_iter().collect())
}

/// Which of these persons were deleted at the source together with their events.
async fn with_events(copy: &Copy<'_>, uuids: &[Uuid]) -> Result<HashSet<Uuid>, CopyError> {
    const TABLE: &str = "posthog_asyncdeletion";
    if uuids.is_empty() || !copy.ctx.has_table(TABLE) {
        return Ok(HashSet::new());
    }
    let keys: Vec<String> = uuids.iter().map(Uuid::to_string).collect();
    let sql = "SELECT key::text FROM posthog_asyncdeletion \
               WHERE deletion_type = 1 AND key = ANY($1)";
    let rows: Vec<(String,)> = copy.ctx.pg(TABLE, sql).bind(keys).all().await?;
    Ok(rows.iter().filter_map(|(key,)| key.parse().ok()).collect())
}

/// Deletes persons here, as they were deleted at the source at `at` or before.
pub async fn delete(
    copy: &Copy<'_>,
    store: &PgPersons,
    team: i64,
    uuids: &[Uuid],
    at: DateTime<Utc>,
    delete_events: bool,
) -> Result<usize, CopyError> {
    if uuids.is_empty() {
        return Ok(0);
    }
    let jobs = PgQueue(copy.pool().clone());
    let deleted = store.delete_copied(TeamId(team), uuids, at, delete_events, &jobs);
    let count = stored(deleted.await)?;
    forget(copy, team, uuids).await?;
    // If they come back as members there, they must become members here.
    sqlx::query(
        "DELETE FROM migration_members WHERE source = $1 AND team_id = $2 \
         AND person_uuid = ANY($3)",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(uuids)
    .execute(copy.pool())
    .await?;
    Ok(count)
}

async fn forget(copy: &Copy<'_>, team: i64, uuids: &[Uuid]) -> Result<(), CopyError> {
    sqlx::query(
        "DELETE FROM migration_persons WHERE source = $1 AND team_id = $2 AND uuid = ANY($3)",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(uuids)
    .execute(copy.pool())
    .await?;
    Ok(())
}

/// Stores persons of one environment, each uuid once. `is_first`: of several persons with
/// one uuid these are the ones that count. Returns how many were deleted here before.
pub async fn store_persons(
    copy: &Copy<'_>,
    store: &PgPersons,
    team: i64,
    mut persons: Vec<ImportedPerson>,
    is_first: bool,
    notes: &mut Notes,
) -> Result<i64, CopyError> {
    let given = free_ids(copy, store, team, &mut persons, notes).await?;
    let uuids: Vec<Uuid> = persons.iter().map(|person| person.uuid).collect();
    let known: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT uuid, hashes FROM migration_persons \
         WHERE source = $1 AND team_id = $2 AND uuid = ANY($3)",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(&uuids)
    .fetch_all(copy.pool())
    .await?;
    let known: HashMap<Uuid, Vec<u8>> = known.into_iter().collect();
    let hashes: Vec<Vec<u8>> = { persons.iter() }
        .map(|person| fingerprint(&person.properties))
        .collect();
    let mut changed = Vec::new();
    for (person, now) in persons.iter().zip(&hashes) {
        if let Some(was) = known
            .get(&person.uuid)
            .filter(|was| is_first && *was != now)
        {
            changed.push(Revision {
                key: person.uuid,
                was: was.clone(),
                now: person.properties.clone(),
                wins: copy.returned,
            });
        }
    }
    let revised = stored(store.revise(TeamId(team), changed).await)?;
    let missing: HashSet<Uuid> = revised.missing.into_iter().collect();
    for uuid in revised.conflicts {
        notes.add(Info, "", both(copy), uuid);
    }
    // A property that somebody has removed here since then must not come back.
    for person in &mut persons {
        if known.contains_key(&person.uuid) && !missing.contains(&person.uuid) {
            person.properties = Properties::new();
        }
    }
    let report = stored(store.import(TeamId(team), persons).await)?;
    stored(store.give(TeamId(team), given).await)?;
    if is_first {
        sqlx::query(
            "INSERT INTO migration_persons (source, team_id, uuid, hashes) \
             SELECT $1, $2, * FROM unnest($3::uuid[], $4::bytea[]) \
             ON CONFLICT (source, team_id, uuid) DO UPDATE SET hashes = excluded.hashes \
             WHERE migration_persons.hashes <> excluded.hashes",
        )
        .bind(copy.target.source())
        .bind(team)
        .bind(uuids)
        .bind(hashes)
        .execute(copy.pool())
        .await?;
    }
    Ok(i64::try_from(report.skipped).unwrap_or(0))
}

/// An import merges persons that share a distinct id. That is right if they were merged at
/// the source, but not if one of them was deleted or split there. Returns the ids that have
/// to go to another person after the import.
async fn free_ids(
    copy: &Copy<'_>,
    store: &PgPersons,
    team: i64,
    persons: &mut [ImportedPerson],
    notes: &mut Notes,
) -> Result<Vec<(String, Uuid)>, CopyError> {
    let of: HashMap<String, Uuid> = { persons.iter() }
        .flat_map(|person| {
            let ids = person.distinct_ids.iter();
            ids.map(|(id, _)| (id.clone(), person.uuid))
        })
        .collect();
    // Only persons that a copy has brought: others are made here from events.
    let owners: Vec<(String, Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT d.distinct_id, p.uuid, p.created_at FROM person_distinct_ids d \
         JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
         JOIN migration_persons r ON r.source = $1 AND r.team_id = p.team_id AND r.uuid = p.uuid \
         WHERE d.team_id = $2 AND d.distinct_id = ANY($3)",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(of.keys().cloned().collect::<Vec<_>>())
    .fetch_all(copy.pool())
    .await?;
    let owners: Vec<_> = { owners.into_iter() }
        .filter(|(id, owner, _)| of.get(id) != Some(owner))
        .collect();
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    let uuids: BTreeSet<Uuid> = owners.iter().map(|(_, owner, _)| *owner).collect();
    let uuids: Vec<Uuid> = uuids.into_iter().collect();
    let live = live(copy, team, &uuids).await?;
    let with_events = with_events(copy, &uuids).await?;
    let made: HashMap<Uuid, DateTime<Utc>> = { persons.iter() }
        .map(|person| (person.uuid, person.created_at))
        .collect();
    let mut given = HashMap::new();
    let mut deleted: BTreeMap<Uuid, DateTime<Utc>> = BTreeMap::new();
    for (id, owner, created_at) in owners {
        let new = of[&id];
        if live.contains_key(&owner) {
            given.insert(id, new);
        } else if made[&new] > created_at + TimeDelta::seconds(1) {
            // A merge keeps the earlier time of both, so this one is a new person.
            let before = made[&new] - TimeDelta::milliseconds(1);
            let at = deleted.entry(owner).or_insert(before);
            *at = before.min(*at);
        }
    }
    for (owner, at) in deleted {
        let events = with_events.contains(&owner);
        let at = at.min(Utc::now());
        if delete(copy, store, team, &[owner], at, events).await? > 0 {
            notes.add(Info, "", DELETED, owner);
        }
    }
    for person in persons {
        person
            .distinct_ids
            .retain(|(id, _)| !given.contains_key(id));
    }
    Ok(given.into_iter().collect())
}

const DELETED: &str = "were deleted at the source since the last copy, and now here too";

/// Deletes persons here that were copied and are gone at the source.
pub async fn persons(
    copy: &Copy<'_>,
    store: &PgPersons,
    teams: &BTreeSet<i64>,
    notes: &mut Notes,
) -> Result<(), CopyError> {
    const PAGE: i64 = 2000;
    let started = Utc::now();
    let mut all = 0;
    let mut gone: BTreeMap<i64, Vec<Uuid>> = BTreeMap::new();
    for team in teams {
        let mut after = Uuid::nil();
        loop {
            let page: Vec<Uuid> = sqlx::query_scalar(
                "SELECT uuid FROM migration_persons WHERE source = $1 AND team_id = $2 \
                 AND uuid > $3 ORDER BY uuid LIMIT $4",
            )
            .bind(copy.target.source())
            .bind(team)
            .bind(after)
            .bind(PAGE)
            .fetch_all(copy.pool())
            .await?;
            let Some(last) = page.last() else { break };
            after = *last;
            all += page.len();
            let live = live(copy, *team, &page).await?;
            let lost = page.into_iter().filter(|uuid| !live.contains_key(uuid));
            let lost: Vec<Uuid> = lost.collect();
            // Those that were merged here need nothing: their events are with the other one.
            let here: HashSet<Uuid> = sqlx::query_scalar(
                "SELECT uuid FROM persons WHERE team_id = $1 AND uuid = ANY($2)",
            )
            .bind(team)
            .bind(&lost)
            .fetch_all(copy.pool())
            .await?
            .into_iter()
            .collect();
            let (here, other): (Vec<Uuid>, Vec<Uuid>) =
                lost.into_iter().partition(|uuid| here.contains(uuid));
            forget(copy, *team, &other).await?;
            if !here.is_empty() {
                gone.entry(*team).or_default().extend(here);
            }
        }
    }
    let count: usize = gone.values().map(Vec::len).sum();
    if count > FEW && count * 5 > all && !copy.options.many_deletes {
        let reason = "are gone at the source, more than a fifth of all. None of them was deleted \
                      here. If this is right, run `migrate copy --allow-many-deletes`";
        notes.count(Blocker, "", reason, count as i64);
        return Ok(());
    }
    for (team, uuids) in gone {
        for part in uuids.chunks(200) {
            let moved = moved(copy, team, part).await?;
            for uuid in &moved {
                let reason =
                    "were merged at the source while the copy ran. The next copy brings it";
                notes.add(Info, "", reason, uuid);
            }
            let events = with_events(copy, part).await?;
            for with in [false, true] {
                let part = part.iter().copied();
                let part =
                    part.filter(|uuid| !moved.contains(uuid) && events.contains(uuid) == with);
                let part: Vec<Uuid> = part.collect();
                delete(copy, store, team, &part, started, with).await?;
                for uuid in part {
                    notes.add(Info, "", DELETED, uuid);
                }
            }
        }
    }
    Ok(())
}

/// Which of these persons, gone at the source, have an id that belongs to somebody else
/// there now. They were merged after the page of the other one was read.
async fn moved(copy: &Copy<'_>, team: i64, uuids: &[Uuid]) -> Result<HashSet<Uuid>, CopyError> {
    const IDS: &str = "posthog_persondistinctid";
    let ids: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT p.uuid, d.distinct_id FROM persons p, LATERAL ( \
             SELECT distinct_id FROM person_distinct_ids d \
             WHERE d.team_id = p.team_id AND d.person_id = p.id LIMIT 20) d \
         WHERE p.team_id = $1 AND p.uuid = ANY($2)",
    )
    .bind(team)
    .bind(uuids)
    .fetch_all(copy.pool())
    .await?;
    let schema = &copy.ctx.schema;
    let table = &schema.person_table;
    let mut only = String::new();
    if schema.has(IDS, "is_deleted") {
        only += " AND NOT coalesce(d.is_deleted, false)";
    }
    if schema.has(table, "is_deleted") {
        only += " AND NOT p.is_deleted";
    }
    let sql = format!(
        "SELECT d.distinct_id::text FROM {IDS} d \
         JOIN {} p ON p.id = d.person_id AND p.team_id = d.team_id \
         WHERE d.team_id = $1 AND d.distinct_id = ANY($2) {only}",
        ident(table)
    );
    let names: Vec<String> = ids.iter().map(|(_, id)| id.clone()).collect();
    let query = copy.ctx.source.persons.query(sql).bind(team).bind(names);
    let there: Vec<(String,)> = query.all().await?;
    let there: HashSet<String> = there.into_iter().map(|(id,)| id).collect();
    let moved = ids.into_iter().filter(|(_, id)| there.contains(id));
    Ok(moved.map(|(uuid, _)| uuid).collect())
}

/// Persons that came with mirrored events and were deleted at the source before a copy saw
/// them, or have come back there since. `requests` has the time of each request.
pub async fn requested(
    copy: &Copy<'_>,
    store: &PgPersons,
    team: i64,
    requests: &[(Uuid, DateTime<Utc>)],
    notes: &mut Notes,
) -> Result<(), CopyError> {
    for part in requests.chunks(1000) {
        let (uuids, times): (Vec<Uuid>, Vec<DateTime<Utc>>) = part.iter().copied().unzip();
        let here: Vec<(Uuid, DateTime<Utc>)> = sqlx::query_as(
            "SELECT p.uuid, w.at FROM unnest($2::uuid[], $3::timestamptz[]) w (uuid, at) \
             JOIN persons p ON p.team_id = $1 AND p.uuid = w.uuid AND p.created_at <= w.at",
        )
        .bind(team)
        .bind(&uuids)
        .bind(times)
        .fetch_all(copy.pool())
        .await?;
        let found: Vec<Uuid> = here.iter().map(|(uuid, _)| *uuid).collect();
        let live = live(copy, team, &found).await?;
        for (uuid, at) in here {
            // One that is older there was not deleted, only its events. A newer one has come
            // back, and is copied after this.
            let stays = live.get(&uuid).is_some_and(|created_at| *created_at <= at);
            if !stays && delete(copy, store, team, &[uuid], at, true).await? > 0 {
                notes.add(Info, "", DELETED, uuid);
            }
        }
    }
    Ok(())
}
