//! Persons, groups, and what refers to persons by their number: members of static cohorts
//! and values of flags that were kept over a login.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use app_core::ids::TeamId;
use app_core::persons::ImportedPerson;
use app_persons::PgPersons;
use app_persons::sync::{GroupKey, Revision, fingerprint};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::gone;
use super::row::Old;
use super::write::{Notes, Sums};
use super::{Copy, CopyError};
use crate::progress::Severity::{Blocker, Info, Warning};
use crate::source::SourceError;

pub const PERSONS: &str = "persons";
pub const GROUPS: &str = "groups";
pub const MEMBERS: &str = "static_cohort_members";
pub const OVERRIDES: &str = "flag_hash_key_overrides";

const OTHER: &str = "have properties that are no JSON object, such as a list or a text. They were copied \
                     without them";
const DEEP: &str = "have a property with more than 128 levels, which is its JSON as text at the \
                    new instance";
const HUGE: &str = "hold a number above 1e308, which is text at the new instance";

/// Without what the database says: that can hold data.
pub fn stored<T>(result: Result<T, app_core::error::ApiError>) -> Result<T, CopyError> {
    result.map_err(|_| CopyError::Stop("the target could not store persons or groups".into()))
}

fn moment(row: &Old, name: &str) -> DateTime<Utc> {
    row.moment(name).unwrap_or_default()
}

/// Ids of the environments that were copied.
pub async fn teams(copy: &Copy<'_>) -> Result<BTreeSet<i64>, CopyError> {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM teams")
        .fetch_all(copy.pool())
        .await?;
    Ok(ids.into_iter().collect())
}

type Ids = HashMap<i64, Vec<(String, i64)>>;

/// Distinct ids of these persons. A person can have so many that not all fit into one
/// answer.
async fn distinct_ids(copy: &Copy<'_>, persons: &[i64]) -> Result<Ids, CopyError> {
    const TABLE: &str = "posthog_persondistinctid";
    let ctx = copy.ctx;
    let live = if ctx.schema.has(TABLE, "is_deleted") {
        "AND NOT coalesce(is_deleted, false)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT person_id::bigint, distinct_id::text, coalesce(version, 0)::bigint FROM {TABLE} \
         WHERE person_id = ANY($1) {live}"
    );
    let mut out = Ids::new();
    let mut parts = vec![persons.to_vec()];
    while let Some(part) = parts.pop() {
        let query = ctx.source.persons.query(sql.clone()).bind(part.clone());
        let rows: Result<Vec<(i64, String, i64)>, SourceError> = query.all().await;
        match rows {
            Ok(rows) => {
                for (person, id, version) in rows {
                    out.entry(person).or_default().push((id, version));
                }
            }
            Err(error) if error.is_limit() && part.len() > 1 => {
                let (first, second) = part.split_at(part.len() / 2);
                parts.extend([first.to_vec(), second.to_vec()]);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(out)
}

pub async fn persons(copy: &Copy<'_>) -> Result<(), CopyError> {
    let store = PgPersons::new(copy.pool().clone());
    let teams = teams(copy).await?;
    let table = copy.ctx.schema.person_table.clone();
    let Some(pages) = copy.keyset(&table, 1000) else {
        return copy.end(PERSONS).await;
    };
    let pages = pages.of_strangers();
    let Some(mut at) = copy.start(PERSONS).await? else {
        return Ok(());
    };
    while !copy.all_pages(&at) {
        let page = pages.page(&copy.ctx.source.persons, at.after()).await?;
        let mut notes = Notes::default();
        let mut sums = Sums {
            read: page.rows.len() as i64,
            ..Sums::default()
        };
        let mut found: Vec<(i64, i64, ImportedPerson)> = Vec::new();
        for (key, text) in Copy::texts(&page)? {
            let Some((row, sent)) = Old::read_with(&text, "properties") else {
                let reason = "cannot be read by this program. They were not copied";
                notes.add(Blocker, "", reason, key);
                continue;
            };
            let (id, team) = (row.number("id"), row.number("team_id"));
            let uuid = row.text("uuid").and_then(|uuid| uuid.parse().ok());
            let (Some(id), Some(team), Some(uuid)) = (id, team, uuid) else {
                notes.add(Blocker, "", "have no uuid or environment", key);
                continue;
            };
            // Deleted at the source: only a mark is left of it.
            if row.is("is_deleted") {
                continue;
            }
            if !teams.contains(&team) {
                let reason = "belong to an environment that was not copied";
                notes.add(Info, "", reason, key);
                continue;
            }
            if sent.is_huge {
                notes.add(Warning, "", HUGE, &key);
            }
            if sent.is_deep {
                notes.add(Warning, "", DEEP, &key);
            }
            if sent.is_other {
                notes.add(Warning, "", OTHER, &key);
            }
            let person = ImportedPerson {
                uuid,
                created_at: moment(&row, "created_at"),
                is_identified: row.is("is_identified"),
                version: row.number("version").unwrap_or(0),
                properties: sent.properties,
                distinct_ids: Vec::new(),
            };
            found.push((team, id, person));
        }
        let numbers: Vec<i64> = found.iter().map(|(_, id, _)| *id).collect();
        let mut ids = distinct_ids(copy, &numbers).await?;
        // The newest first: of two persons with one uuid it is the one that counts.
        found.sort_by_key(|(team, _, person)| (*team, person.uuid, -person.version));
        let mut rounds: Vec<BTreeMap<i64, Vec<ImportedPerson>>> = Vec::new();
        let mut last = (0, Uuid::nil(), 0);
        for (team, id, mut person) in found {
            person.distinct_ids = ids.remove(&id).unwrap_or_default();
            last = if (last.0, last.1) == (team, person.uuid) {
                (team, person.uuid, last.2 + 1)
            } else {
                (team, person.uuid, 0)
            };
            if last.2 > 0 {
                let reason = "have the same uuid as another one. They are one person here";
                notes.add(Info, "", reason, id);
            }
            if rounds.len() <= last.2 {
                rounds.push(BTreeMap::new());
            }
            rounds[last.2].entry(team).or_default().push(person);
        }
        for (number, round) in rounds.into_iter().enumerate() {
            for (team, persons) in round {
                let count = persons.len() as i64;
                let is_first = number == 0;
                let skipped =
                    gone::store_persons(copy, &store, team, persons, is_first, &mut notes).await?;
                let skipped = skipped.min(count);
                if skipped > 0 {
                    let reason = "persons were deleted at the new instance, and stay deleted";
                    notes.count(Info, "", reason, skipped);
                }
                sums.written += count - skipped;
            }
        }
        sums.skipped = sums.read - sums.written;
        // Importing a page again changes nothing, so it can be saved after that.
        copy.save(&mut at, page.next, sums, notes).await?;
    }
    let mut notes = Notes::default();
    gone::persons(copy, &store, &teams, &mut notes).await?;
    copy.end_with(PERSONS, notes).await
}

type Group = (GroupKey, Map<String, Value>);

pub async fn groups(copy: &Copy<'_>) -> Result<(), CopyError> {
    let store = PgPersons::new(copy.pool().clone());
    let teams = teams(copy).await?;
    let Some(pages) = copy.keyset("posthog_group", 500) else {
        return copy.end(GROUPS).await;
    };
    let pages = pages.of_strangers();
    let Some(mut at) = copy.start(GROUPS).await? else {
        return Ok(());
    };
    loop {
        let page = pages.page(&copy.ctx.source.persons, at.after()).await?;
        let mut notes = Notes::default();
        let mut sums = Sums {
            read: page.rows.len() as i64,
            ..Sums::default()
        };
        let mut changes: BTreeMap<i64, Vec<Group>> = BTreeMap::new();
        for (id, text) in Copy::texts(&page)? {
            let Some((row, sent)) = Old::read_with(&text, "group_properties") else {
                let reason = "cannot be read by this program. They were not copied";
                notes.add(Blocker, "", reason, id);
                continue;
            };
            let team = row.number("team_id").unwrap_or_default();
            let index = row.number("group_type_index");
            let index = index.and_then(|index| u8::try_from(index).ok());
            let Some(type_index) = index.filter(|index| *index < 5 && teams.contains(&team)) else {
                let reason = "belong to an environment or a type that was not copied";
                notes.add(Info, "", reason, id);
                continue;
            };
            if sent.is_huge {
                notes.add(Warning, "", HUGE, &id);
            }
            if sent.is_deep {
                notes.add(Warning, "", DEEP, &id);
            }
            if sent.is_other {
                notes.add(Warning, "", OTHER, &id);
            }
            let key = GroupKey {
                type_index,
                key: row.any_text(&["group_key"]).to_owned(),
                created_at: moment(&row, "created_at"),
            };
            let of_team = changes.entry(team).or_default();
            of_team.push((key, sent.properties));
        }
        for (team, changes) in changes {
            let count = changes.len();
            let missing = store_groups(copy, &store, team, changes, &mut notes).await?;
            sums.written += (count - missing) as i64;
        }
        sums.skipped = sums.read - sums.written;
        if !copy.save(&mut at, page.next, sums, notes).await? {
            break;
        }
    }
    copy.end(GROUPS).await
}

/// Returns how many could not be stored.
async fn store_groups(
    copy: &Copy<'_>,
    store: &PgPersons,
    team: i64,
    groups: Vec<Group>,
    notes: &mut Notes,
) -> Result<usize, CopyError> {
    let types: Vec<i16> = groups
        .iter()
        .map(|(key, _)| key.type_index.into())
        .collect();
    let keys: Vec<String> = groups.iter().map(|(key, _)| key.key.clone()).collect();
    let known: Vec<(i16, String, Vec<u8>)> = sqlx::query_as(
        "SELECT type_index, group_key, hashes FROM migration_groups \
         WHERE source = $1 AND team_id = $2 AND (type_index, group_key) IN \
             (SELECT * FROM unnest($3::smallint[], $4::text[]))",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(&types)
    .bind(&keys)
    .fetch_all(copy.pool())
    .await?;
    let known: HashMap<(i16, String), Vec<u8>> = { known }
        .into_iter()
        .map(|(index, key, hashes)| ((index, key), hashes))
        .collect();
    let hashes: Vec<Vec<u8>> = groups.iter().map(|(_, set)| fingerprint(set)).collect();
    let place = |key: &GroupKey| (i16::from(key.type_index), key.key.clone());
    let revisions = groups.into_iter().map(|(key, now)| Revision {
        // What came with events since the start of the mirror is newer than a first copy.
        was: known.get(&place(&key)).cloned().unwrap_or_default(),
        key,
        now,
        wins: copy.returned,
    });
    let revised = stored(store.revise_groups(TeamId(team), revisions.collect()).await)?;
    for key in &revised.missing {
        let reason = "have a key or properties that are too large. They were not copied";
        notes.add(Blocker, "", reason, format!("type {}", key.type_index));
    }
    let both = { revised.conflicts.iter() }.filter(|key| known.contains_key(&place(key)));
    let both = both.count() as i64;
    if both > 0 {
        notes.count(Info, "", gone::both(copy), both);
    }
    sqlx::query(
        "INSERT INTO migration_groups (source, team_id, type_index, group_key, hashes) \
         SELECT $1, $2, * FROM unnest($3::smallint[], $4::text[], $5::bytea[]) \
         ON CONFLICT (source, team_id, type_index, group_key) DO UPDATE SET hashes = excluded.hashes",
    )
    .bind(copy.target.source())
    .bind(team)
    .bind(types)
    .bind(keys)
    .bind(hashes)
    .execute(copy.pool())
    .await?;
    Ok(revised.missing.len())
}

/// `uuids` and `teams` are parallel. Members that were copied before are not added again:
/// if they are not here, somebody has removed them here. Locks the persons, so that a merge at the same time
/// cannot lose a member.
const ADD_MEMBERS: &str = "WITH wanted AS (\
         SELECT DISTINCT w.team_id, w.uuid FROM unnest($2::bigint[], $3::uuid[]) w (team_id, uuid)), \
     found AS (\
         SELECT w.team_id, w.uuid, p.id FROM wanted w \
         JOIN persons p ON p.team_id = w.team_id AND p.uuid = w.uuid \
         UNION \
         SELECT w.team_id, w.uuid, m.person_id FROM wanted w \
         JOIN merged_persons m ON m.team_id = w.team_id AND m.uuid = w.uuid), \
     fresh AS (\
         SELECT team_id, id FROM found f WHERE NOT EXISTS (\
             SELECT 1 FROM migration_members r WHERE r.source = $4 AND r.cohort_id = $1 \
             AND r.team_id = f.team_id AND r.person_uuid = f.uuid)), \
     locked AS (\
         SELECT p.team_id, p.uuid FROM persons p \
         WHERE (p.team_id, p.id) IN (SELECT team_id, id FROM fresh) ORDER BY p.id FOR KEY SHARE), \
     added AS (\
         INSERT INTO static_cohort_members (cohort_id, team_id, person_uuid) \
         SELECT $1, team_id, uuid FROM locked ON CONFLICT DO NOTHING), \
     noted AS (\
         INSERT INTO migration_members (source, cohort_id, team_id, person_uuid, run) \
         SELECT DISTINCT $4, $1, team_id, uuid, $5 FROM found \
         ON CONFLICT (source, cohort_id, team_id, person_uuid) DO UPDATE SET run = excluded.run) \
     SELECT count(*) FROM (SELECT DISTINCT team_id, uuid FROM found) f";

/// Members of the cohort that this run has not seen: they were removed at the source. One
/// stays if another member there is the same person here.
const REMOVE_MEMBERS: &str = "WITH old AS (\
         DELETE FROM migration_members WHERE source = $1 AND cohort_id = $2 AND run <> $3 \
         RETURNING team_id, person_uuid), \
     person AS (\
         SELECT p.team_id, p.id, p.uuid FROM old o \
         JOIN persons p ON p.team_id = o.team_id AND p.uuid = o.person_uuid \
         UNION \
         SELECT p.team_id, p.id, p.uuid FROM old o \
         JOIN merged_persons m ON m.team_id = o.team_id AND m.uuid = o.person_uuid \
         JOIN persons p ON p.team_id = m.team_id AND p.id = m.person_id), \
     removed AS (\
         DELETE FROM static_cohort_members c USING person p \
         WHERE c.cohort_id = $2 AND c.team_id = p.team_id AND c.person_uuid = p.uuid \
         AND NOT EXISTS (\
             SELECT 1 FROM migration_members r WHERE r.source = $1 AND r.cohort_id = $2 \
             AND r.team_id = p.team_id AND r.run = $3 AND (r.person_uuid = p.uuid OR r.person_uuid \
                 IN (SELECT m.uuid FROM merged_persons m \
                     WHERE m.team_id = p.team_id AND m.person_id = p.id))) \
         RETURNING 1) \
     SELECT count(*) FROM removed";

/// Members are in both databases of the source, and each of them can lack some.
pub async fn static_members(copy: &Copy<'_>) -> Result<(), CopyError> {
    /// Per page.
    const MOST: usize = 5000;
    #[derive(Deserialize)]
    struct Member {
        team: i64,
        person: Uuid,
    }
    let Some(mut at) = copy.start(MEMBERS).await? else {
        return Ok(());
    };
    let ctx = copy.ctx;
    let cohorts: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM cohorts WHERE is_static ORDER BY id")
            .fetch_all(copy.pool())
            .await?;
    let persons = crate::source::ident(&ctx.schema.person_table);
    let clickhouse = ctx
        .schema
        .clickhouse
        .data("person_static_cohort")
        .map(|table| table.path());
    // One unit per cohort and database. The cursor is the last one that is done.
    let done = |at: &super::At| -> Option<(i64, i64)> {
        let after = at.after()?;
        Some((after.first()?.parse().ok()?, after.get(1)?.parse().ok()?))
    };
    for cohort in cohorts {
        for store in [0, 1] {
            if done(&at).is_some_and(|last| (cohort, store) <= last) {
                continue;
            }
            let mut notes = Notes::default();
            let mut sums = Sums::default();
            let (mut last_id, mut last_person) = (0, Uuid::nil());
            loop {
                let members: Vec<Member> = if store == 0 {
                    if !ctx.has_table("posthog_cohortpeople") {
                        break;
                    }
                    let sql = format!(
                        "SELECT c.id::bigint, p.team_id::bigint, p.uuid FROM \
                         (SELECT id, person_id FROM posthog_cohortpeople \
                          WHERE cohort_id = $1 AND id > $2 ORDER BY id LIMIT {MOST}) c \
                         LEFT JOIN {persons} p ON p.id = c.person_id ORDER BY c.id"
                    );
                    let query = ctx.source.persons.query(sql).bind(cohort).bind(last_id);
                    let rows: Vec<(i64, Option<i64>, Option<Uuid>)> = query.all().await?;
                    let Some(last) = rows.last() else { break };
                    last_id = last.0;
                    let known = rows.iter().filter_map(|row| {
                        Some(Member {
                            team: row.1?,
                            person: row.2?,
                        })
                    });
                    let known: Vec<Member> = known.collect();
                    sums.read += (rows.len() - known.len()) as i64;
                    known
                } else {
                    let Some(path) = &clickhouse else { break };
                    let sql = format!(
                        "SELECT toInt64(team_id) AS team, person_id AS person FROM {path} \
                         WHERE cohort_id = {{cohort:Int64}} AND person_id > {{after:UUID}} \
                         GROUP BY team_id, person_id ORDER BY person_id, team_id LIMIT {MOST}"
                    );
                    let query = ctx
                        .ch(sql)
                        .param("cohort", cohort)
                        .param("after", last_person);
                    let rows: Vec<Member> = query.all().await?;
                    let Some(last) = rows.last() else { break };
                    last_person = last.person;
                    rows
                };
                if members.is_empty() {
                    continue;
                }
                let (teams, uuids): (Vec<i64>, Vec<Uuid>) = members
                    .iter()
                    .map(|member| (member.team, member.person))
                    .unzip();
                let mut unique: Vec<(i64, Uuid)> = members
                    .iter()
                    .map(|member| (member.team, member.person))
                    .collect();
                unique.sort_unstable();
                unique.dedup();
                let found: i64 = sqlx::query_scalar(ADD_MEMBERS)
                    .bind(cohort)
                    .bind(teams)
                    .bind(uuids)
                    .bind(copy.target.source())
                    .bind(&copy.run)
                    .fetch_one(copy.pool())
                    .await?;
                sums.read += unique.len() as i64;
                sums.written += found;
            }
            sums.skipped = sums.read - sums.written;
            if sums.skipped > 0 {
                let reason = "members of static cohorts are persons that were deleted or do not \
                              exist. They were not copied";
                notes.count(Info, &format!("cohort {cohort}"), reason, sums.skipped);
            }
            // Only now all members in both databases are known.
            if store == 1 {
                let removed: i64 = sqlx::query_scalar(REMOVE_MEMBERS)
                    .bind(copy.target.source())
                    .bind(cohort)
                    .bind(&copy.run)
                    .fetch_one(copy.pool())
                    .await?;
                if removed > 0 {
                    let reason = "members of static cohorts were removed at the source since the \
                                  last copy, and now here too";
                    notes.count(Info, &format!("cohort {cohort}"), reason, removed);
                }
            }
            let next = vec![cohort.to_string(), store.to_string()];
            copy.save(&mut at, Some(next), sums, notes).await?;
        }
    }
    copy.end(MEMBERS).await
}

pub async fn overrides(copy: &Copy<'_>) -> Result<(), CopyError> {
    const TABLE: &str = "posthog_featureflaghashkeyoverride";
    let Some(pages) = copy.keyset(TABLE, 2000) else {
        return copy.end(OVERRIDES).await;
    };
    let Some(mut at) = copy.start(OVERRIDES).await? else {
        return Ok(());
    };
    let persons = crate::source::ident(&copy.ctx.schema.person_table);
    loop {
        let page = pages.page(&copy.ctx.source.persons, at.after()).await?;
        let mut notes = Notes::default();
        let mut rows = Vec::new();
        for (_, text) in Copy::texts(&page)? {
            rows.extend(Old::read(&text).map(|row| row.0));
        }
        let numbers = rows.iter().filter_map(|row| row.number("person_id"));
        let numbers: BTreeSet<i64> = numbers.collect();
        let sql = format!("SELECT id::bigint, uuid FROM {persons} WHERE id = ANY($1)");
        let query = copy.ctx.source.persons.query(sql);
        let uuids: Vec<(i64, Uuid)> = query
            .bind(numbers.into_iter().collect::<Vec<_>>())
            .all()
            .await?;
        let uuids: HashMap<i64, Uuid> = uuids.into_iter().collect();
        let mut columns = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for row in &rows {
            let uuid = row.number("person_id").and_then(|id| uuids.get(&id));
            let key = row.any_text(&["hash_key"]);
            // The marker that events without cookies carry is not the id of a visitor.
            if let (Some(uuid), Some(team), true) =
                (uuid, row.number("team_id"), key != "$posthog_cookieless")
            {
                columns.0.push(team);
                columns.1.push(*uuid);
                columns
                    .2
                    .push(row.any_text(&["feature_flag_key"]).to_owned());
                columns.3.push(key.to_owned());
            }
        }
        let mut transaction = copy.pool().begin().await?;
        // In the order of the persons, as everything that locks them. What is there stays.
        let found: i64 = sqlx::query_scalar(
            "WITH wanted AS (SELECT * FROM unnest($1::bigint[], $2::uuid[], $3::text[], $4::text[]) \
                 WITH ORDINALITY w (team_id, uuid, flag_key, hash_key, n)), \
             found AS (SELECT w.team_id, coalesce(p.id, m.person_id) AS person_id, w.flag_key, \
                 w.hash_key, w.n FROM wanted w \
                 LEFT JOIN persons p ON p.team_id = w.team_id AND p.uuid = w.uuid \
                 LEFT JOIN merged_persons m ON m.team_id = w.team_id AND m.uuid = w.uuid \
                 WHERE coalesce(p.id, m.person_id) IS NOT NULL), \
             added AS (INSERT INTO flag_hash_key_overrides (team_id, person_id, flag_key, hash_key) \
                 SELECT team_id, person_id, flag_key, hash_key FROM found \
                 ORDER BY person_id, flag_key, n ON CONFLICT DO NOTHING) \
             SELECT count(*) FROM found",
        )
        .bind(columns.0)
        .bind(columns.1)
        .bind(columns.2)
        .bind(columns.3)
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        let sums = Sums {
            read: page.rows.len() as i64,
            written: found,
            skipped: page.rows.len() as i64 - found,
            ..Sums::default()
        };
        if sums.skipped > 0 {
            let reason = "kept values of flags belong to persons that were deleted, or to no \
                          visitor. They were not copied";
            notes.count(Info, "", reason, sums.skipped);
        }
        if !copy.save(&mut at, page.next, sums, notes).await? {
            break;
        }
    }
    copy.end(OVERRIDES).await
}
