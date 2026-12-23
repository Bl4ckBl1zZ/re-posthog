//! Compares every group of both sides: the hash of its properties, and the properties
//! themselves only where that differs.

use std::collections::{BTreeMap, HashMap, HashSet};

use app_persons::sync::had;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::persons::HEAVY;
use super::teams;
use crate::check::Ctx;
use crate::copy::{CopyError, Sent};
use crate::progress::TargetProgress;
use crate::report::{Found, Section};

const TABLE: &str = "posthog_group";
const PAGE: i64 = 5000;
/// Of each kind of difference and each type, so that a report stays readable.
const LISTED: usize = 1000;

/// Type and key.
type Key = (i16, String);

const LOST: &str = "not here";
const GONE: &str = "gone at the source";
const LACKS: &str = "lacks a property";
const OLDER: &str = "older value";
const ALTERED: &str = "changed here";
const NEW: &str = "only here";
const OTHER: &str = "properties are no object";

/// All groups of the source with the md5 of their properties, in small pages.
async fn there(ctx: &Ctx<'_>, team: i64) -> Result<HashMap<Key, Uuid>, CopyError> {
    let mut out = HashMap::new();
    let mut last = 0;
    loop {
        let sql = format!(
            "SELECT id::bigint, group_type_index::smallint, group_key::text, \
             md5(group_properties::text)::uuid FROM {TABLE} \
             WHERE team_id = $1 AND id > $2 ORDER BY id LIMIT {PAGE}"
        );
        let query = ctx.source.persons.query(sql).bind(team).bind(last);
        let rows: Vec<(i64, i16, String, Uuid)> = query.all().await?;
        let Some(row) = rows.last() else {
            return Ok(out);
        };
        last = row.0;
        out.extend(
            rows.into_iter()
                .map(|(_, kind, key, hash)| ((kind, key), hash)),
        );
    }
}

async fn here(target: &TargetProgress, team: i64) -> Result<HashMap<Key, Uuid>, CopyError> {
    let mut out = HashMap::new();
    let mut after: Key = (-1, String::new());
    loop {
        let rows: Vec<(i16, String, Uuid)> = sqlx::query_as(
            "SELECT type_index, group_key, md5(properties::text)::uuid FROM groups \
             WHERE team_id = $1 AND (type_index, group_key) > ($2, $3) \
             ORDER BY type_index, group_key LIMIT $4",
        )
        .bind(team)
        .bind(after.0)
        .bind(&after.1)
        .bind(PAGE)
        .fetch_all(target.pool())
        .await?;
        let Some(row) = rows.last() else {
            return Ok(out);
        };
        after = (row.0, row.1.clone());
        out.extend(
            rows.into_iter()
                .map(|(kind, key, hash)| ((kind, key), hash)),
        );
    }
}

fn split(keys: &[Key]) -> (Vec<i16>, Vec<String>) {
    keys.iter().cloned().unzip()
}

/// Which of these groups a copy has brought, with the hashes from then.
async fn copied(
    target: &TargetProgress,
    team: i64,
    keys: &[Key],
) -> Result<HashMap<Key, Vec<u8>>, CopyError> {
    let mut out = HashMap::new();
    for part in keys.chunks(PAGE as usize) {
        let (kinds, names) = split(part);
        let rows: Vec<(i16, String, Vec<u8>)> = sqlx::query_as(
            "SELECT type_index, group_key, hashes FROM migration_groups \
             WHERE source = $1 AND team_id = $2 AND (type_index, group_key) IN \
                 (SELECT * FROM unnest($3::smallint[], $4::text[]))",
        )
        .bind(target.source())
        .bind(team)
        .bind(kinds)
        .bind(names)
        .fetch_all(target.pool())
        .await?;
        out.extend(rows.into_iter().map(|(kind, key, was)| ((kind, key), was)));
    }
    Ok(out)
}

/// How a group differs that is on both sides.
fn difference(old: &Map<String, Value>, new: &Map<String, Value>, was: &[u8]) -> &'static str {
    let mut found = NEW;
    for (key, value) in old {
        match new.get(key) {
            None => return LACKS,
            Some(mine) if mine == value => {}
            Some(_) if had(was, key, value) == Some(true) => found = ALTERED,
            Some(_) => return OLDER,
        }
    }
    found
}

pub async fn compare(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    section: &mut Section,
) -> Result<(), CopyError> {
    if !ctx.has_table(TABLE) {
        return Ok(());
    }
    let mut sums = Vec::new();
    let mut list = Vec::new();
    for (team, project, _) in teams(target).await? {
        let names: Vec<(i16, String)> =
            sqlx::query_as("SELECT type_index, group_type FROM group_types WHERE project_id = $1")
                .bind(project)
                .fetch_all(target.pool())
                .await?;
        let names: HashMap<i16, String> = names.into_iter().collect();
        let name = |kind: i16| {
            let known = names.get(&kind).cloned();
            known.unwrap_or_else(|| format!("type {kind}"))
        };
        let (old, new) = (there(ctx, team).await?, here(target, team).await?);
        let mut found: BTreeMap<(i16, &'static str), Vec<String>> = BTreeMap::new();
        let mut add = |(kind, key): Key, what| found.entry((kind, what)).or_default().push(key);
        let only_here: Vec<Key> = { new.keys() }
            .filter(|key| !old.contains_key(*key))
            .cloned()
            .collect();
        let known: HashSet<Key> = copied(target, team, &only_here)
            .await?
            .into_keys()
            .collect();
        for key in only_here {
            let what = if known.contains(&key) { GONE } else { NEW };
            add(key, what);
        }
        let mut other = Vec::new();
        for (key, hash) in &old {
            match new.get(key) {
                None => add(key.clone(), LOST),
                Some(mine) if mine != hash => other.push(key.clone()),
                Some(_) => {}
            }
        }
        for part in other.chunks(HEAVY) {
            let was = copied(target, team, part).await?;
            let (kinds, keys) = split(part);
            type Row = (i16, String, String);
            // None: they are no object.
            let read = |rows: Vec<Row>| -> HashMap<Key, Option<Map<String, Value>>> {
                let rows = rows.into_iter().map(|(kind, key, text)| {
                    let sent = match text.as_str() {
                        "null" => Some(Sent::default()),
                        text => Sent::read(text),
                    };
                    ((kind, key), sent.map(|sent| sent.properties))
                });
                rows.collect()
            };
            let sql = format!(
                "SELECT group_type_index::smallint, group_key::text, group_properties::text \
                 FROM {TABLE} WHERE team_id = $1 AND (group_type_index, group_key) IN \
                     (SELECT * FROM unnest($2::smallint[], $3::text[]))"
            );
            let query = ctx.source.persons.query(sql).bind(team);
            let before = read(query.bind(kinds.clone()).bind(keys.clone()).all().await?);
            let rows: Vec<Row> = sqlx::query_as(
                "SELECT type_index, group_key, properties::text FROM groups WHERE team_id = $1 \
                 AND (type_index, group_key) IN (SELECT * FROM unnest($2::smallint[], $3::text[]))",
            )
            .bind(team)
            .bind(kinds)
            .bind(keys)
            .fetch_all(target.pool())
            .await?;
            let after = read(rows);
            for key in part {
                if let (Some(before), Some(after)) = (before.get(key), after.get(key)) {
                    let was = was.get(key).map_or(&[][..], Vec::as_slice);
                    let what = match (before, after) {
                        (Some(before), Some(after)) => difference(before, after, was),
                        _ => OTHER,
                    };
                    add(key.clone(), what);
                }
            }
        }

        let kinds = old.keys().chain(new.keys()).map(|key| key.0);
        let kinds: std::collections::BTreeSet<i16> = kinds.collect();
        for kind in kinds {
            let count = |keys: &HashMap<Key, Uuid>| keys.keys().filter(|key| key.0 == kind).count();
            let of = |what| found.get(&(kind, what)).map_or(0, Vec::len);
            sums.push(vec![
                json!(team),
                json!(name(kind)),
                json!(count(&old)),
                json!(count(&new)),
                json!(of(LOST)),
                json!(of(GONE)),
                json!(of(LACKS)),
                json!(of(OLDER)),
                json!(of(ALTERED)),
            ]);
        }
        for ((kind, what), mut keys) in found {
            keys.sort_unstable();
            let item = format!("environment {team}, {}", name(kind));
            let ids = Found::of(&keys);
            match what {
                LOST => {
                    let reason = "are not here. New at the source since the copy? `migrate copy` \
                                  brings them";
                    section.block("groups", &item, reason, ids);
                }
                LACKS => {
                    let reason = "lack a property that they have at the source. New since the \
                                  copy? `migrate copy` brings it. Removed here on purpose? Then \
                                  accept it";
                    section.block("groups", &item, reason, ids);
                }
                GONE => {
                    let reason = "were copied and are gone at the source. They stay here: delete \
                                  them if they should go";
                    section.warn("groups", &item, reason, ids);
                }
                OLDER => {
                    let reason = "have a property with another value at the source. Changed since \
                                  the copy? `migrate copy` brings it";
                    section.warn("groups", &item, reason, ids);
                }
                OTHER => {
                    let reason = "have properties at the source that are no JSON object, such as \
                                  a list or a text. They are here without them";
                    section.warn("groups", &item, reason, ids);
                }
                ALTERED => {
                    let reason = "have another value here than was copied, and the source still \
                                  has the old one. Did a newer event or somebody change it here? \
                                  Then it is right";
                    section.warn("groups", &item, reason, ids);
                }
                _ => {
                    let reason = "are only here, or have more properties, from events that were \
                                  sent to this instance";
                    section.info("groups", &item, reason, ids);
                    continue;
                }
            }
            let more = keys.len().saturating_sub(LISTED);
            for key in keys.into_iter().take(LISTED) {
                list.push(vec![
                    json!(team),
                    json!(name(kind)),
                    json!(what),
                    json!(key),
                ]);
            }
            if more > 0 {
                let text = format!("and {more} more");
                list.push(vec![
                    json!(team),
                    json!(name(kind)),
                    json!(what),
                    json!(text),
                ]);
            }
        }
    }
    let columns = [
        "environment",
        "type",
        "there",
        "here",
        LOST,
        GONE,
        LACKS,
        OLDER,
        ALTERED,
    ];
    section.whole_table("Groups, all compared", &columns, sums);
    let columns = ["environment", "type", "what", "group"];
    section.whole_table("Groups that differ", &columns, list);
    Ok(())
}
