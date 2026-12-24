//! Changes that people make: properties, deletions, splits.

use std::collections::HashSet;

use app_core::activity::{self, Entry};
use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::migration;
use app_core::persons::{
    GroupChange, MAX_PROPERTIES_BYTES, Merge, MergeKind, PersonChange, Properties, person_uuid,
};
use app_core::secrets::Secrets;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::erase::{self, Request};
use crate::erase_recordings;
use crate::results;
use crate::store::{Group, Groups, load_groups, save_groups};
use crate::text::{clean, clean_all, is_illegal, size_all};
use crate::work::{BRIEF, Outbox, Steps, Work, deleted_person_row, override_row};

/// Persons that are merged into one in one call.
pub(crate) const MAX_MERGE: usize = 100;
/// Ids that get persons of their own in one call.
const MAX_SPLIT: usize = 10_000;

/// How the API names a person.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Key {
    Id(i64),
    Uuid(Uuid),
}

impl Key {
    pub(crate) fn parse(text: &str) -> Result<Self, ApiError> {
        let id = text.parse().map(Self::Id);
        let uuid = || text.parse().map(Self::Uuid);
        id.or_else(|_| uuid()).map_err(|_| ApiError::NotFound)
    }
}

async fn begin(context: &Context, team: TeamId) -> Result<Work, ApiError> {
    Work::begin(&context.postgres, team, Steps::default(), BRIEF).await
}

/// For the activity log, which many can read: no values and no distinct ids.
async fn record(
    work: &mut Work,
    access: &TeamAccess,
    person: Uuid,
    action: &str,
    detail: Value,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Person",
        item: &person.to_string(),
        action,
        detail,
    };
    Ok(activity::record(&mut work.transaction, entry).await?)
}

/// Returns the id of the person.
pub(crate) async fn set_properties(
    context: &Context,
    access: &TeamAccess,
    key: Key,
    set: Properties,
    unset: Vec<String>,
) -> Result<i64, ApiError> {
    let team = access.team.id;
    let set = clean_all(set);
    let unset: Vec<_> = unset.iter().map(|key| clean(key)).collect();
    let mut work = begin(context, team).await?;
    let (ids, uuids) = match key {
        Key::Id(id) => (vec![id], vec![]),
        Key::Uuid(uuid) => (vec![], vec![uuid]),
    };
    work.load(HashSet::new(), uuids, ids).await?;
    let person = match key {
        Key::Id(id) => work.by_id(id),
        Key::Uuid(uuid) => work.by_uuid(uuid),
    };
    let person = person.ok_or(ApiError::NotFound)?;
    let detail = json!({"set": set.keys().collect::<Vec<_>>(), "unset": unset});
    let change = PersonChange {
        distinct_id: String::new(),
        event_uuid: Uuid::nil(),
        timestamp: DateTime::UNIX_EPOCH,
        process: true,
        merge: None,
        identify: false,
        force: true,
        set,
        set_once: Properties::new(),
        unset,
        unread: None,
    };
    if work.update(person, &change, true) {
        let detail = format!("The person would have more than {MAX_PROPERTIES_BYTES} bytes.");
        return Err(ApiError::invalid("properties", detail));
    }
    work.save().await?;
    let id = work.row_id(person).ok_or(ApiError::NotFound)?;
    let uuid = work.uuid(person);
    record(&mut work, access, uuid, "updated", detail).await?;
    work.commit().await?;
    Ok(id)
}

/// What goes with a deleted person, in the background.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Also {
    pub(crate) events: bool,
    pub(crate) recordings: bool,
}

/// Which persons to delete.
pub(crate) enum Selection {
    Keys(Vec<Key>),
    DistinctIds(Vec<String>),
}

/// Returns how many there were.
pub(crate) async fn delete(
    context: &Context,
    access: &TeamAccess,
    selection: Selection,
    also: Also,
) -> Result<usize, ApiError> {
    let (mut row_ids, mut uuids, mut distinct_ids) = (vec![], vec![], vec![]);
    match selection {
        Selection::DistinctIds(ids) => {
            distinct_ids = ids.iter().map(|id| clean(id)).collect();
        }
        Selection::Keys(keys) => {
            for key in keys {
                match key {
                    Key::Id(id) => row_ids.push(id),
                    Key::Uuid(uuid) => uuids.push(uuid),
                }
            }
        }
    }
    let team = access.team.id;
    let mut work = begin(context, team).await?;
    // The lock also stops whoever adds a flag override at this moment.
    let persons: Vec<(i64, Uuid)> = sqlx::query_as(
        "SELECT id, uuid FROM persons
         WHERE team_id = $1 AND id = ANY(ARRAY(
             SELECT id FROM persons WHERE team_id = $1 AND (id = ANY($2) OR uuid = ANY($3))
             UNION ALL
             SELECT person_id FROM person_distinct_ids
             WHERE team_id = $1 AND distinct_id = ANY($4)))
         ORDER BY id FOR UPDATE",
    )
    .bind(team)
    .bind(row_ids)
    .bind(uuids)
    .bind(distinct_ids)
    .fetch_all(&mut *work.transaction)
    .await?;
    if persons.is_empty() {
        return Ok(0);
    }
    let requested_at = work.now;
    let uuids = remove(&mut work, persons, also).await?;
    if also.events {
        remember_erased(&mut work, &context.secrets, &uuids).await?;
    }
    let count = uuids.len();
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Person",
        item: "",
        action: "deleted",
        detail: json!({"delete_events": also.events, "delete_recordings": also.recordings}),
    };
    let uuids: Vec<String> = uuids.iter().map(Uuid::to_string).collect();
    activity::record_all(&mut work.transaction, entry, &uuids).await?;
    let request = Request { team, requested_at };
    if also.events {
        let job = erase::job(&request).map_err(ApiError::internal)?;
        context.jobs.enqueue_in(&mut work.transaction, job).await?;
    }
    if also.recordings {
        for job in erase_recordings::jobs(request).map_err(ApiError::internal)? {
            context.jobs.enqueue_in(&mut work.transaction, job).await?;
        }
    }
    work.commit().await?;
    Ok(count)
}

/// For the copy of a migration that is under way, or comes after a rollback: it must not
/// bring the events of these deleted persons back.
async fn remember_erased(
    work: &mut Work,
    secrets: &Secrets,
    persons: &[Uuid],
) -> Result<(), ApiError> {
    if !migration::remembers_deletes(&mut *work.transaction).await? {
        return Ok(());
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT unnest(distinct_ids) FROM person_deletions
         WHERE team_id = $1 AND person_uuid = ANY($2) AND requested_at = $3",
    )
    .bind(work.team)
    .bind(persons)
    .bind(work.now)
    .fetch_all(&mut *work.transaction)
    .await?;
    let hashes = ids.iter().map(|id| secrets.erased_id_hash(work.team, id));
    let hashes: Vec<Vec<u8>> = hashes.map(Vec::from).collect();
    sqlx::query(
        "INSERT INTO erased_distinct_ids AS known (team_id, id_hash, erased_at)
         SELECT $1, id_hash, $3 FROM unnest($2::bytea[]) AS id_hash
         ON CONFLICT (team_id, id_hash) DO UPDATE
         SET erased_at = greatest(known.erased_at, excluded.erased_at)",
    )
    .bind(work.team)
    .bind(hashes)
    .bind(work.now)
    .execute(&mut *work.transaction)
    .await?;
    Ok(())
}

/// Removes persons that the caller has locked, with everything that belongs to them, and
/// notes that they were deleted at `work.now`. Returns their uuids.
pub(crate) async fn remove(
    work: &mut Work,
    persons: Vec<(i64, Uuid)>,
    also: Also,
) -> Result<Vec<Uuid>, ApiError> {
    let team = work.team;
    let (ids, uuids): (Vec<_>, Vec<_>) = persons.into_iter().unzip();
    let owned: Vec<(i64, String)> = sqlx::query_as(
        "DELETE FROM person_distinct_ids WHERE team_id = $1 AND person_id = ANY($2)
         RETURNING person_id, distinct_id",
    )
    .bind(team)
    .bind(&ids)
    .fetch_all(&mut *work.transaction)
    .await?;
    let owner = |(person, id)| Some((uuids[ids.binary_search(&person).ok()?], id));
    let (owners, distinct_ids): (Vec<_>, Vec<_>) = owned.into_iter().filter_map(owner).unzip();
    work.detach("deleted_at", &distinct_ids).await?;
    // Persons that were merged into these go too, or an import would bring them back.
    // The jobs that delete events and recordings need the distinct ids.
    let kept = match also.events || also.recordings {
        true => distinct_ids.len(),
        false => 0,
    };
    let requested_at = work.now;
    let gone: Vec<Uuid> = sqlx::query_scalar(
        "WITH flags AS (
             DELETE FROM flag_hash_key_overrides WHERE team_id = $1 AND person_id = ANY($2)
         ), members AS (
             DELETE FROM static_cohort_members WHERE team_id = $1 AND person_uuid = ANY($3)
         )
         INSERT INTO person_deletions
             (team_id, person_uuid, delete_events, requested_at, distinct_ids, delete_recordings)
         SELECT $1, uuid, $4, $5, coalesce(ids, '{}'), $8 FROM (
             SELECT uuid FROM unnest($3::uuid[]) AS deleted (uuid)
             UNION SELECT uuid FROM merged_persons WHERE team_id = $1 AND person_id = ANY($2)
         ) AS gone
         LEFT JOIN (
             SELECT uuid, array_agg(id) AS ids FROM unnest($6::uuid[], $7::text[]) AS own (uuid, id)
             GROUP BY uuid
         ) AS owned USING (uuid)
         RETURNING person_uuid",
    )
    .bind(team)
    .bind(&ids)
    .bind(&uuids)
    .bind(also.events)
    .bind(requested_at)
    .bind(&owners[..kept])
    .bind(&distinct_ids[..kept])
    .bind(also.recordings)
    .fetch_all(&mut *work.transaction)
    .await?;
    sqlx::query("DELETE FROM persons WHERE team_id = $1 AND id = ANY($2)")
        .bind(team)
        .bind(&ids)
        .execute(&mut *work.transaction)
        .await?;
    forget_deliveries(&mut work.transaction, team, &gone, &distinct_ids, None).await?;
    forget_results(work, &gone.into_iter().collect()).await?;

    // The same ids can come back with another person, which must not be hidden by
    // what ClickHouse knows from now.
    let mut outbox = Outbox::default();
    for uuid in &uuids {
        outbox.add("person", deleted_person_row(team, *uuid, work.version));
    }
    for (uuid, distinct_id) in owners.iter().zip(&distinct_ids) {
        let row = override_row(team, distinct_id, *uuid, work.version, true);
        outbox.add("override", row);
    }
    work.enqueue(outbox).await?;
    Ok(uuids)
}

/// Destinations keep who an event was from for some days, and for up to 30 days whose events are
/// left out. What waits is still sent, as it reads the event when it is sent. `until`: only
/// events up to this time, as somebody can have come back with the same id.
pub(crate) async fn forget_deliveries(
    db: &mut PgConnection,
    team: TeamId,
    persons: &[Uuid],
    distinct_ids: &[String],
    until: Option<DateTime<Utc>>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE destination_deliveries SET distinct_id = NULL
         WHERE distinct_id = ANY($2) AND ($3::timestamptz IS NULL OR event_timestamp <= $3)
             AND destination_id IN (SELECT id FROM destinations WHERE team_id = $1)",
    )
    .bind(team)
    .bind(distinct_ids)
    .bind(until)
    .execute(&mut *db)
    .await?;
    // The keys are a person or, without one, a distinct id, and then perhaps a space and the name
    // of an event. At worst one more event of somebody else is sent.
    let persons: Vec<String> = persons.iter().map(Uuid::to_string).collect();
    sqlx::query(
        "DELETE FROM destination_masks m USING destinations d
         WHERE d.id = m.destination_id AND d.team_id = $1
             AND (left(m.key, 36) = ANY($2) OR m.key = ANY($3)
                 OR m.key !~ '^[0-9a-f]{8}-[0-9a-f-]{27}'
                     AND EXISTS (SELECT FROM unnest($3::text[]) AS own (id)
                         WHERE starts_with(m.key, own.id || ' ')))",
    )
    .bind(team)
    .bind(persons)
    .bind(distinct_ids)
    .execute(db)
    .await?;
    Ok(())
}

/// The results of the last batch have the properties of its persons.
async fn forget_results(work: &mut Work, persons: &HashSet<Uuid>) -> Result<(), ApiError> {
    let stored: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT results FROM person_batches WHERE team_id = $1")
            .bind(work.team)
            .fetch_optional(&mut *work.transaction)
            .await?;
    let Some(stored) = stored else {
        return Ok(());
    };
    let changed = results::forget(&stored, persons).map_err(ApiError::Internal)?;
    if let Some(changed) = changed {
        sqlx::query("UPDATE person_batches SET results = $2 WHERE team_id = $1")
            .bind(work.team)
            .bind(changed)
            .execute(&mut *work.transaction)
            .await?;
    }
    Ok(())
}

/// Merges `sources` into the person `target`, whose properties win. Returns its id.
pub(crate) async fn merge(
    context: &Context,
    access: &TeamAccess,
    target: Uuid,
    sources: &[Uuid],
) -> Result<i64, ApiError> {
    let team = access.team.id;
    let mut work = begin(context, team).await?;
    // Merges go by distinct id. One that stands for many people cannot be used.
    let mut ids: Vec<String> = vec![];
    for uuid in std::iter::once(&target).chain(sources) {
        let owned: Vec<String> = sqlx::query_scalar(
            "SELECT d.distinct_id FROM persons p
             JOIN person_distinct_ids d ON d.team_id = p.team_id AND d.person_id = p.id
             WHERE p.team_id = $1 AND p.uuid = $2 LIMIT 100",
        )
        .bind(team)
        .bind(uuid)
        .fetch_all(&mut *work.transaction)
        .await?;
        if owned.is_empty() && *uuid == target {
            return Err(ApiError::NotFound);
        }
        let usable = owned.into_iter().find(|id| !is_illegal(id));
        let missing = || ApiError::invalid("ids", format!("Person {uuid} cannot be merged."));
        ids.push(usable.ok_or_else(missing)?);
    }
    work.load(ids.iter().cloned().collect(), vec![], vec![])
        .await?;
    for source in &ids[1..] {
        work.apply(&PersonChange {
            distinct_id: ids[0].clone(),
            event_uuid: Uuid::nil(),
            timestamp: work.now,
            process: true,
            merge: Some(Merge {
                source: source.clone(),
                kind: MergeKind::Force,
            }),
            identify: false,
            force: true,
            set: Properties::new(),
            set_once: Properties::new(),
            unset: vec![],
            unread: None,
        });
    }
    work.save().await?;
    let person = work.by_uuid(target).ok_or(ApiError::NotFound)?;
    let id = work.row_id(person).ok_or(ApiError::NotFound)?;
    let detail = json!({"persons": sources});
    record(&mut work, access, target, "people_merged_into", detail).await?;
    work.commit().await?;
    Ok(id)
}

/// Makes a group that nobody has sent yet.
pub(crate) async fn create_group(
    context: &Context,
    access: &TeamAccess,
    type_index: u8,
    key: &str,
    properties: Properties,
) -> Result<(), ApiError> {
    let mut work = begin(context, access.team.id).await?;
    let is_known = "SELECT EXISTS (SELECT FROM group_types g JOIN teams t
        ON t.project_id = g.project_id WHERE t.id = $1 AND g.type_index = $2)";
    let is_known = sqlx::query_scalar(is_known)
        .bind(access.team.id)
        .bind(i16::from(type_index));
    if !is_known.fetch_one(&mut *work.transaction).await? {
        let detail = "There is no group type with this number.";
        return Err(ApiError::invalid("group_type_index", detail));
    }
    let place = (type_index, clean(key));
    let groups = load_groups(&mut work, std::iter::once(&place)).await?;
    if !groups.is_empty() {
        let detail = "There is a group with this key already.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let properties = clean_all(properties);
    if size_all(&properties) > MAX_PROPERTIES_BYTES {
        let detail = format!("The group would have more than {MAX_PROPERTIES_BYTES} bytes.");
        return Err(ApiError::invalid("group_properties", detail));
    }
    let names: Vec<_> = properties.keys().cloned().collect();
    let item = format!("{type_index}:{}", place.1);
    let group = Group::new(work.now, properties);
    save_groups(&mut work, Groups::from_iter([(place, group)])).await?;
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Group",
        item: &item,
        action: "created",
        detail: json!({ "set": names }),
    };
    activity::record(&mut work.transaction, entry).await?;
    work.commit().await
}

/// Changes the properties of a group that exists.
pub(crate) async fn set_group(
    context: &Context,
    access: &TeamAccess,
    type_index: u8,
    key: &str,
    set: Properties,
    unset: Vec<String>,
) -> Result<(), ApiError> {
    let mut work = begin(context, access.team.id).await?;
    let change = GroupChange {
        type_index,
        key: clean(key),
        set: clean_all(set),
        timestamp: work.now,
        unread: None,
    };
    let place = (type_index, change.key.clone());
    let mut groups = load_groups(&mut work, std::iter::once(&place)).await?;
    let group = groups.values_mut().next().ok_or(ApiError::NotFound)?;
    let names: Vec<_> = change.set.keys().cloned().collect();
    group.properties.extend(change.set);
    for key in &unset {
        group.properties.remove(&clean(key));
    }
    if size_all(&group.properties) > MAX_PROPERTIES_BYTES {
        let detail = format!("The group would have more than {MAX_PROPERTIES_BYTES} bytes.");
        return Err(ApiError::invalid("properties", detail));
    }
    group.changed = true;
    save_groups(&mut work, groups).await?;
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope: "Group",
        item: &format!("{type_index}:{}", change.key),
        action: "updated",
        detail: json!({"set": names, "unset": unset}),
    };
    activity::record(&mut work.transaction, entry).await?;
    work.commit().await
}

pub(crate) enum Split {
    /// All ids but this one, or but the first one.
    AllBut(Option<String>),
    These(Vec<String>),
}

/// Gives each of the ids a person of its own, without properties. What the person
/// knows stays with it.
pub(crate) async fn split(
    context: &Context,
    access: &TeamAccess,
    key: Key,
    split: Split,
) -> Result<(), ApiError> {
    let team = access.team.id;
    let mut work = begin(context, team).await?;
    let (id, uuid) = match key {
        Key::Id(id) => (Some(id), None),
        Key::Uuid(uuid) => (None, Some(uuid)),
    };
    let person: Option<(i64, Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, uuid, created_at FROM persons WHERE team_id = $1 AND (id = $2 OR uuid = $3)",
    )
    .bind(team)
    .bind(id)
    .bind(uuid)
    .fetch_optional(&mut *work.transaction)
    .await?;
    let (id, old, created_at) = person.ok_or(ApiError::NotFound)?;
    let mut owned: Vec<String> = sqlx::query_scalar(
        "SELECT distinct_id FROM person_distinct_ids
         WHERE team_id = $1 AND person_id = $2 ORDER BY version, distinct_id",
    )
    .bind(team)
    .bind(id)
    .fetch_all(&mut *work.transaction)
    .await?;
    let known: HashSet<_> = owned.iter().cloned().collect();
    match split {
        Split::AllBut(main) => {
            if main.as_ref().is_some_and(|main| !known.contains(main)) {
                return Err(ApiError::invalid("main_distinct_id", "Not on this person."));
            }
            let main = main.or_else(|| owned.first().cloned());
            owned.retain(|id| Some(id) != main.as_ref());
        }
        Split::These(ids) => {
            let ids: HashSet<_> = ids.into_iter().collect();
            let attr = "distinct_ids_to_split";
            if !ids.is_subset(&known) {
                return Err(ApiError::invalid(attr, "Some are not on this person."));
            }
            if ids.len() == owned.len() {
                return Err(ApiError::invalid(attr, "Must leave at least one."));
            }
            owned.retain(|id| ids.contains(id));
        }
    }
    if owned.is_empty() {
        return Ok(());
    }
    if owned.len() > MAX_SPLIT {
        let detail = format!("One call can split off at most {MAX_SPLIT} ids.");
        return Err(ApiError::invalid("distinct_ids_to_split", detail));
    }
    let ids = owned;
    let mut uuids: Vec<_> = ids.iter().map(|id| person_uuid(team, id)).collect();
    let taken: Vec<Uuid> =
        sqlx::query_scalar("SELECT uuid FROM persons WHERE team_id = $1 AND uuid = ANY($2)")
            .bind(team)
            .bind(&uuids)
            .fetch_all(&mut *work.transaction)
            .await?;
    let taken: HashSet<_> = taken.into_iter().collect();
    for uuid in &mut uuids {
        if taken.contains(uuid) {
            *uuid = Uuid::new_v4();
        }
    }
    work.detach("split_at", &ids).await?;
    sqlx::query(
        "WITH known AS (
             DELETE FROM merged_persons WHERE team_id = $1 AND uuid = ANY($2)
         ), made AS (
             INSERT INTO persons (team_id, uuid, created_at, version)
             SELECT $1, uuid, $3, $4 FROM unnest($2::uuid[]) AS new (uuid)
             RETURNING id, uuid
         )
         UPDATE person_distinct_ids AS id SET person_id = made.id, version = $4
         FROM made JOIN unnest($2::uuid[], $5::text[]) AS new (uuid, distinct_id) USING (uuid)
         WHERE id.team_id = $1 AND id.distinct_id = new.distinct_id",
    )
    .bind(team)
    .bind(&uuids)
    .bind(created_at)
    .bind(work.version)
    .bind(&ids)
    .execute(&mut *work.transaction)
    .await?;
    let mut outbox = Outbox::default();
    for (uuid, id) in uuids.iter().zip(&ids) {
        let person = crate::work::empty_person_row(team, *uuid, created_at, work.version);
        outbox.add("person", person);
        outbox.add(
            "override",
            override_row(team, id, *uuid, work.version, false),
        );
    }
    work.enqueue(outbox).await?;
    let detail = json!({"new_persons": uuids});
    record(&mut work, access, old, "split_person", detail).await?;
    work.commit().await
}
