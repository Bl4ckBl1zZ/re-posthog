//! Compares every person of both sides, with little work if they are equal.
//!
//! Both databases make one sum for a range of uuids: of hashes over the properties, the
//! distinct ids and whether the person is identified. Only of ranges with another sum are
//! the hashes read, and only of persons with another hash the data.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use app_persons::sync::had;
use serde_json::{Map, Value, json};
use sqlx::AssertSqlSafe;
use uuid::Uuid;

use super::teams;
use crate::check::Ctx;
use crate::copy::{CopyError, Sent};
use crate::progress::TargetProgress;
use crate::report::{Found, Section};
use crate::source::ident;

/// Persons in one range.
const RANGE: i64 = 2000;
/// Read with all their properties at the same time. Those of one person can take 58 MB, and they
/// are read from both sides.
pub(super) const HEAVY: usize = 8;

/// How one side is asked.
struct Side {
    table: String,
    live: &'static str,
    /// Which distinct ids belong to the person `p`.
    ids: String,
}

impl Side {
    fn source(ctx: &Ctx<'_>) -> Self {
        const IDS: &str = "posthog_persondistinctid";
        let table = &ctx.schema.person_table;
        let live_id = if ctx.schema.has(IDS, "is_deleted") {
            "AND NOT coalesce(d.is_deleted, false)"
        } else {
            ""
        };
        Self {
            table: ident(table),
            live: if ctx.schema.has(table, "is_deleted") {
                "AND NOT p.is_deleted"
            } else {
                ""
            },
            ids: format!("{IDS} d WHERE d.person_id = p.id {live_id}"),
        }
    }

    fn target() -> Self {
        Self {
            table: "persons".into(),
            live: "",
            ids: "person_distinct_ids d WHERE d.team_id = p.team_id AND d.person_id = p.id".into(),
        }
    }

    /// `$1` is the team, `$2` and `$3` are the range, without its start.
    fn persons(&self) -> String {
        format!(
            "SELECT p.uuid, md5(concat_ws(' ', p.uuid::text, p.is_identified::text, \
                 md5(p.properties::text), md5((SELECT string_agg(d.distinct_id, chr(1) \
                 ORDER BY d.distinct_id COLLATE \"C\") FROM {}))::text)) AS hash \
             FROM {} p WHERE p.team_id = $1 AND p.uuid > $2 AND p.uuid <= $3 {}",
            self.ids, self.table, self.live
        )
    }

    fn sum(&self) -> String {
        format!(
            "SELECT count(*), coalesce(sum(('x' || left(hash, 15))::bit(60)::bigint), 0)::text \
             FROM ({}) h",
            self.persons()
        )
    }

    fn data(&self) -> String {
        format!(
            "SELECT p.uuid, p.properties::text, p.is_identified, \
                 coalesce((SELECT array_agg(d.distinct_id::text) FROM {}), '{{}}') \
             FROM {} p WHERE p.team_id = $1 AND p.uuid = ANY($2) {}",
            self.ids, self.table, self.live
        )
    }
}

#[derive(Default)]
struct Person {
    properties: Map<String, Value>,
    /// These are no JSON object, so there are none.
    is_other: bool,
    is_identified: bool,
    ids: BTreeSet<String>,
    /// How many there have this uuid.
    count: usize,
}

type Data = (Uuid, String, bool, Vec<String>);

fn persons_of(rows: Vec<Data>) -> HashMap<Uuid, Person> {
    let mut out: HashMap<Uuid, Person> = HashMap::new();
    for (uuid, text, is_identified, ids) in rows {
        let person = out.entry(uuid).or_default();
        let sent = Sent::read(&text);
        person.is_other |= sent.is_none() && text != "null";
        person.properties = sent.unwrap_or_default().properties;
        person.is_identified |= is_identified;
        person.ids.extend(ids);
        person.count += 1;
    }
    out
}

#[derive(Default)]
struct Differences {
    /// Not here.
    lost: Vec<Uuid>,
    deleted_here: Vec<Uuid>,
    /// Have a distinct id there that is not theirs here.
    detached: Vec<Uuid>,
    lacking: Vec<Uuid>,
    /// Changed at the source since the copy.
    older: Vec<Uuid>,
    not_identified: Vec<Uuid>,
    /// Have another value here, and the one that was copied is still there.
    altered: Vec<Uuid>,
    /// More ids or properties here.
    ours: Vec<Uuid>,
    /// Have properties there that are no JSON object.
    other: Vec<Uuid>,
    /// Were copied, and are gone at the source.
    gone: Vec<Uuid>,
    /// Only ever here.
    new: Vec<Uuid>,
}

pub async fn compare(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    let (there, here) = (Side::source(ctx), Side::target());
    let mut table = Vec::new();
    for (team, ..) in teams(target).await? {
        let mut found = Differences::default();
        let (mut all_there, mut all_here) = (0, 0);
        let mut after = Uuid::nil();
        loop {
            let last: Option<Uuid> = sqlx::query_scalar(
                "SELECT uuid FROM persons WHERE team_id = $1 AND uuid > $2 \
                 ORDER BY uuid OFFSET $3 LIMIT 1",
            )
            .bind(team)
            .bind(after)
            .bind(RANGE - 1)
            .fetch_optional(target.pool())
            .await?;
            let until = last.unwrap_or(Uuid::max());
            let (rows, sum) = range(
                ctx,
                target,
                (&there, &here),
                (team, after, until),
                &mut found,
            )
            .await?;
            all_there += rows;
            all_here += sum;
            if last.is_none() {
                break;
            }
            after = until;
        }
        table.push(vec![
            json!(team),
            json!(all_there),
            json!(all_here),
            json!(found.lost.len()),
            json!(found.detached.len()),
            json!(found.lacking.len()),
            json!(found.older.len()),
        ]);
        report(section, team, &found);
    }
    let columns = [
        "environment",
        "there",
        "here",
        "not here",
        "without an id",
        "lack a property",
        "older value",
    ];
    section.table("Persons, all compared", &columns, table);
    Ok(())
}

fn report(section: &mut Section, team: i64, found: &Differences) {
    let item = format!("environment {team}");
    let reason = "are not here. New at the source since the copy? `migrate copy` brings them";
    section.block("persons", &item, reason, Found::of(&found.lost));
    let reason = "have a distinct id that does not belong to them here. Merged or split at the \
                  source since the copy? `migrate copy` brings it";
    section.block("persons", &item, reason, Found::of(&found.detached));
    let reason = "lack a property that they have at the source. New since the copy? \
                  `migrate copy` brings it. Removed here on purpose? Then accept it";
    section.block("persons", &item, reason, Found::of(&found.lacking));
    let reason = "were copied and are gone at the source. `migrate copy` deletes or merges them";
    section.warn("persons", &item, reason, Found::of(&found.gone));
    let reason = "have a property with another value at the source. Changed since the copy? \
                  `migrate copy` brings it";
    section.warn("persons", &item, reason, Found::of(&found.older));
    let reason = "are identified at the source and not here. `migrate copy` brings it";
    section.warn("persons", &item, reason, Found::of(&found.not_identified));
    let reason = "were copied and then deleted at the new instance";
    section.info("persons", &item, reason, Found::of(&found.deleted_here));
    let reason = "have another value here than was copied, and the source still has the old one. \
                  Did a newer event or somebody change it here? Then it is right";
    section.warn("persons", &item, reason, Found::of(&found.altered));
    let reason = "have properties at the source that are no JSON object, such as a list or a text. \
                  They are here without them";
    section.warn("persons", &item, reason, Found::of(&found.other));
    let reason = "have more ids or properties than at the source, \
                  or stand for several persons with one uuid there";
    section.info("persons", &item, reason, Found::of(&found.ours));
    let reason = "are only here, from events that were sent to this instance";
    section.info("persons", &item, reason, Found::of(&found.new));
}

/// Returns how many persons are in the range there and here.
async fn range(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    (there, here): (&Side, &Side),
    (team, after, until): (i64, Uuid, Uuid),
    found: &mut Differences,
) -> Result<(i64, i64), CopyError> {
    let source = &ctx.source.persons;
    let pool = target.pool();
    let query = source.query(there.sum()).bind(team).bind(after).bind(until);
    let old: (i64, String) = query.one().await?;
    let new: (i64, String) = sqlx::query_as(AssertSqlSafe(here.sum()))
        .bind(team)
        .bind(after)
        .bind(until)
        .fetch_one(pool)
        .await?;
    let counts = (old.0, new.0);
    if old == new {
        return Ok(counts);
    }
    let query = source.query(there.persons());
    let old: Vec<(Uuid, String)> = query.bind(team).bind(after).bind(until).all().await?;
    let new: Vec<(Uuid, String)> = sqlx::query_as(AssertSqlSafe(here.persons()))
        .bind(team)
        .bind(after)
        .bind(until)
        .fetch_all(pool)
        .await?;
    // Some can have the same uuid there.
    let of = |rows: Vec<(Uuid, String)>| {
        let mut out: BTreeMap<Uuid, BTreeSet<String>> = BTreeMap::new();
        for (uuid, hash) in rows {
            out.entry(uuid).or_default().insert(hash);
        }
        out
    };
    let (old, mut new) = (of(old), of(new));
    let mut other = Vec::new();
    for (uuid, hash) in old {
        if new.remove(&uuid).as_ref() != Some(&hash) {
            other.push(uuid);
        }
    }
    let only_here: Vec<Uuid> = new.into_keys().collect();
    let copied: HashSet<Uuid> = {
        sqlx::query_scalar(
        "SELECT uuid FROM migration_persons WHERE source = $1 AND team_id = $2 AND uuid = ANY($3)",
    )
    .bind(target.source())
    .bind(team)
    .bind(&only_here)
    .fetch_all(pool)
    .await?
    }
    .into_iter()
    .collect();
    let (gone, only_here): (Vec<Uuid>, Vec<Uuid>) = only_here
        .into_iter()
        .partition(|uuid| copied.contains(uuid));
    found.gone.extend(gone);
    found.new.extend(only_here);
    for part in other.chunks(HEAVY) {
        let query = source.query(there.data()).bind(team).bind(part.to_vec());
        let old = persons_of(query.all().await?);
        differences(target, here, team, old, found).await?;
    }
    Ok(counts)
}

/// Looks at persons of the source that are not the same here.
async fn differences(
    target: &TargetProgress,
    here: &Side,
    team: i64,
    there: HashMap<Uuid, Person>,
    found: &mut Differences,
) -> Result<(), CopyError> {
    let pool = target.pool();
    let uuids: Vec<Uuid> = there.keys().copied().collect();
    // Those that were merged into another person here have its properties and ids.
    let merged: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT m.uuid, p.uuid FROM merged_persons m \
         JOIN persons p ON p.team_id = m.team_id AND p.id = m.person_id \
         WHERE m.team_id = $1 AND m.uuid = ANY($2)",
    )
    .bind(team)
    .bind(&uuids)
    .fetch_all(pool)
    .await?;
    let merged: HashMap<Uuid, Uuid> = merged.into_iter().collect();
    let deleted: HashSet<Uuid> = {
        sqlx::query_scalar(
            "SELECT person_uuid FROM person_deletions WHERE team_id = $1 AND person_uuid = ANY($2)",
        )
        .bind(team)
        .bind(&uuids)
        .fetch_all(pool)
        .await?
    }
    .into_iter()
    .collect();
    let copied: Vec<(Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT uuid, hashes FROM migration_persons \
         WHERE source = $1 AND team_id = $2 AND uuid = ANY($3)",
    )
    .bind(target.source())
    .bind(team)
    .bind(&uuids)
    .fetch_all(pool)
    .await?;
    let copied: HashMap<Uuid, Vec<u8>> = copied.into_iter().collect();
    let all: Vec<Uuid> = uuids.iter().chain(merged.values()).copied().collect();
    let rows: Vec<Data> = sqlx::query_as(AssertSqlSafe(here.data()))
        .bind(team)
        .bind(all)
        .fetch_all(pool)
        .await?;
    let here = persons_of(rows);
    for (uuid, old) in there {
        let Some(new) = here.get(merged.get(&uuid).unwrap_or(&uuid)) else {
            if deleted.contains(&uuid) {
                found.deleted_here.push(uuid);
            } else {
                found.lost.push(uuid);
            }
            continue;
        };
        if !old.ids.is_subset(&new.ids) {
            found.detached.push(uuid);
        }
        let was = copied.get(&uuid).map_or(&[][..], Vec::as_slice);
        let (mut lacks, mut is_older, mut is_ours) = (false, false, false);
        for (key, value) in &old.properties {
            let mine = new.properties.get(key);
            if mine == Some(value) {
                continue;
            }
            if mine.is_none() {
                lacks = true;
            // The source still has what was copied, so the change was made here.
            } else if had(was, key, value) == Some(true) {
                is_ours = true;
            } else if old.count == 1 {
                is_older = true;
            }
        }
        if lacks {
            found.lacking.push(uuid);
        }
        if is_older {
            found.older.push(uuid);
        }
        if old.is_identified && !new.is_identified {
            found.not_identified.push(uuid);
        }
        if old.is_other {
            found.other.push(uuid);
        } else if is_ours {
            found.altered.push(uuid);
        } else if !lacks && !is_older {
            found.ours.push(uuid);
        }
    }
    Ok(())
}
