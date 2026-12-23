//! From the log to Postgres and ClickHouse.
//!
//! A batch is repeated until it worked, so every step may happen twice. Equal
//! event rows collapse in the table and in queries (`FINAL`). The product must do
//! better on cost, not on the result.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result};
use app_core::schema;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::Shared;
use crate::capture::{Event, Record};

pub static READY: AtomicBool = AtomicBool::new(false);

const BATCH_BYTES: usize = 4 << 20;
/// Distinct ids whose person is remembered.
const KNOWN: usize = 50_000;

const REPLAY: &str = "CREATE TABLE IF NOT EXISTS standin_replay (team_id Int64, session_id String, \
    window_id String, uuid UUID, received_at DateTime64(3, 'UTC'), items String CODEC(ZSTD(1))) \
    ENGINE = ReplacingMergeTree ORDER BY (team_id, session_id, uuid) \
    SETTINGS fsync_after_insert = 1, fsync_part_directory = 1";

async fn migrate(app: &Shared) -> Result<()> {
    schema::migrate_postgres(&app.postgres).await?;
    schema::migrate_clickhouse(&app.postgres, &app.clickhouse).await?;
    app.clickhouse.statement(REPLAY).execute().await?;
    Ok(())
}

async fn insert(app: &Shared, table: &str, rows: &[Value], token: &str) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut data = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut data, row)?;
        data.push(b'\n');
    }
    app.clickhouse
        .statement(format!("INSERT INTO {table} FORMAT JSONEachRow"))
        .setting("date_time_input_format", "best_effort")
        .setting("max_partitions_per_insert_block", 0)
        .insert(data.into(), Some(token))
        .await?;
    Ok(())
}

pub async fn run(app: Shared) {
    while let Err(error) = migrate(&app).await {
        eprintln!("standin: databases are not ready: {error:#}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    READY.store(true, Ordering::Release);
    let mut known = Known::default();
    loop {
        let (records, next) = match app.log.read(BATCH_BYTES).await {
            Ok(batch) => batch,
            Err(error) => {
                eprintln!("standin: reading the log: {error:#}");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let records: Vec<Record> = records
            .iter()
            .filter_map(|record| serde_json::from_slice(record).ok())
            .collect();
        // Decided once per batch, so that a repeated batch is the same.
        let copies: Vec<_> = records
            .iter()
            .map(|record| {
                let number = match record {
                    Record::Event(event) => event.properties.get("lt_seq").and_then(Value::as_u64),
                    Record::Replay(_) => None,
                };
                app.faults.copies(number)
            })
            .collect();
        let token = format!("{}-{next}", app.log.committed());
        while let Err(error) = process(&app, &records, &copies, &token, &mut known).await {
            eprintln!("standin: trying again: {error:#}");
            known.clear();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        while let Err(error) = app.log.commit(next) {
            eprintln!("standin: commit: {error:#}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

#[derive(Clone, Copy)]
struct Team {
    id: i64,
    project: i64,
    anonymize: bool,
}

type Known = HashMap<(i64, String), (Uuid, DateTime<Utc>)>;

/// Rows for ClickHouse next to the events.
#[derive(Default)]
struct Changes {
    persons: BTreeMap<(i64, Uuid), Value>,
    owners: BTreeMap<(i64, String), Value>,
    groups: Vec<Value>,
}

fn micros(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

async fn process(
    app: &Shared,
    records: &[Record],
    copies: &[u32],
    token: &str,
    known: &mut Known,
) -> Result<()> {
    let mut teams: HashMap<&str, Option<Team>> = HashMap::new();
    let mut connection = app.postgres.acquire().await?;
    for record in records {
        let token = match record {
            Record::Event(event) => &event.token,
            Record::Replay(replay) => &replay.token,
        };
        if !teams.contains_key(token.as_str()) {
            let row: Option<(i64, i64, bool)> = sqlx::query_as(
                "SELECT id, project_id, anonymize_ips FROM teams WHERE api_token = $1",
            )
            .bind(token)
            .fetch_optional(&mut *connection)
            .await?;
            teams.insert(
                token,
                row.map(|(id, project, anonymize)| Team {
                    id,
                    project,
                    anonymize,
                }),
            );
        }
    }
    let mut changes = Changes::default();
    let (mut events, mut replays) = (Vec::new(), Vec::new());
    let mut near_midnight = HashMap::new();
    let mut transaction = sqlx::Connection::begin(&mut *connection).await?;
    for (record, copies) in records.iter().zip(copies) {
        match record {
            Record::Event(event) => {
                let Some(Some(team)) = teams.get(event.token.as_str()) else {
                    continue;
                };
                let first = first_time(app, *team, event, &mut near_midnight).await?;
                let row =
                    event_row(&mut transaction, *team, event, first, &mut changes, known).await?;
                let Some(row) = row.filter(|_| *copies > 0) else {
                    continue;
                };
                if *copies > 1 {
                    let mut again = row.clone();
                    again["timestamp"] = micros(first + TimeDelta::days(1)).into();
                    events.push(again);
                }
                events.push(row);
            }
            Record::Replay(replay) => {
                let Some(Some(team)) = teams.get(replay.token.as_str()) else {
                    continue;
                };
                replays.push(json!({
                    "team_id": team.id,
                    "session_id": replay.session_id,
                    "window_id": replay.window_id,
                    "uuid": replay.uuid,
                    "received_at": micros(replay.received_at),
                    "items": replay.items.to_string(),
                }));
            }
        }
    }
    let persons: Vec<_> = changes.persons.into_values().collect();
    let owners: Vec<_> = changes.owners.into_values().collect();
    insert(app, "persons", &persons, token).await?;
    insert(app, "person_overrides", &owners, token).await?;
    insert(app, "groups", &changes.groups, token).await?;
    // Not before ClickHouse has them: after a kill in between, the records would come again,
    // but change nothing any more. Rows that are there already come again with their version.
    transaction.commit().await?;
    insert(app, "standin_replay", &replays, token).await?;
    insert(app, "events", &events, token).await
}

/// The time that the event was first stored with. Sent again, its corrected time can be on
/// the other side of midnight UTC, where the table would keep both.
async fn first_time(
    app: &Shared,
    team: Team,
    event: &Event,
    of_batch: &mut HashMap<(i64, Uuid), DateTime<Utc>>,
) -> Result<DateTime<Utc>> {
    let near = TimeDelta::minutes(5);
    if (event.timestamp - near).date_naive() == (event.timestamp + near).date_naive() {
        return Ok(event.timestamp);
    }
    if let Some(first) = of_batch.get(&(team.id, event.uuid)) {
        return Ok(*first);
    }
    let rows: Vec<Value> = app
        .clickhouse
        .statement(
            "SELECT toString(toUnixTimestamp64Micro(timestamp)) AS at FROM events \
             WHERE team_id = {team:Int64} AND uuid = {uuid:UUID} LIMIT 1",
        )
        .param("team", team.id)
        .param("uuid", event.uuid)
        .rows()
        .await?;
    let stored = rows
        .first()
        .and_then(|row| row["at"].as_str()?.parse().ok());
    let first = stored
        .and_then(DateTime::from_timestamp_micros)
        .unwrap_or(event.timestamp);
    of_batch.insert((team.id, event.uuid), first);
    Ok(first)
}

/// docs/compat/sdk/events.md, "Order of processing". `None`: the event is dropped.
async fn event_row(
    database: &mut PgConnection,
    team: Team,
    event: &Event,
    timestamp: DateTime<Utc>,
    changes: &mut Changes,
    known: &mut Known,
) -> Result<Option<Value>> {
    let mut properties = event.properties.clone();
    let special = matches!(
        event.event.as_str(),
        "$identify" | "$create_alias" | "$merge_dangerously" | "$groupidentify"
    );
    let personless = properties.get("$process_person_profile") == Some(&false.into());
    if event.event == "$performance_event" || (personless && special) {
        return Ok(None);
    }
    if team.anonymize {
        properties.remove("$ip");
    } else {
        properties
            .entry("$ip")
            .or_insert_with(|| event.ip.clone().into());
    }
    let mut groups: [String; 5] = Default::default();
    let person = if personless {
        for name in ["$set", "$set_once", "$unset"] {
            properties.remove(name);
        }
        let own = Uuid::new_v5(
            &Uuid::NAMESPACE_OID,
            format!("{}:{}", team.id, event.distinct_id).as_bytes(),
        );
        (own, event.timestamp)
    } else {
        properties.remove("$process_person_profile");
        if let Some(Value::Object(named)) = properties.get("$groups") {
            for (kind, key) in named {
                if let Some(index) = group_index(database, team, kind).await? {
                    groups[index as usize] = text(key);
                }
            }
        }
        if event.event == "$groupidentify" {
            group_identify(database, team, &properties, changes).await?;
        }
        person(database, team, event, &properties, changes, known).await?
    };
    let session = properties.get("$session_id").map(text).unwrap_or_default();
    let chain = properties
        .remove("$elements_chain")
        .map(|chain| text(&chain))
        .unwrap_or_default();
    Ok(Some(json!({
        "team_id": team.id,
        "uuid": event.uuid,
        "event": event.event,
        "distinct_id": event.distinct_id,
        "timestamp": micros(timestamp),
        "created_at": micros(event.received_at),
        "properties": Value::Object(properties).to_string(),
        "elements_chain": chain,
        "person_id": person.0,
        "person_created_at": micros(person.1),
        "person_properties": "{}",
        "person_mode": if personless { "propertyless" } else { "full" },
        "group_0": groups[0], "group_1": groups[1], "group_2": groups[2],
        "group_3": groups[3], "group_4": groups[4],
        "session_id": session,
        "historical_migration": false,
        "version": event.received_at.timestamp_micros(),
    })))
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

async fn group_index(database: &mut PgConnection, team: Team, kind: &str) -> Result<Option<i16>> {
    let find = "SELECT type_index FROM group_types WHERE project_id = $1 AND group_type = $2";
    let found: Option<(i16,)> = sqlx::query_as(find)
        .bind(team.project)
        .bind(kind)
        .fetch_optional(&mut *database)
        .await?;
    if let Some((index,)) = found {
        return Ok(Some(index));
    }
    let made: Option<(i16,)> = sqlx::query_as(
        "INSERT INTO group_types (project_id, type_index, group_type) \
         SELECT $1, count(*)::smallint, $2 FROM group_types WHERE project_id = $1 HAVING count(*) < 5 \
         RETURNING type_index",
    )
    .bind(team.project)
    .bind(kind)
    .fetch_optional(database)
    .await?;
    Ok(made.map(|(index,)| index))
}

async fn group_identify(
    database: &mut PgConnection,
    team: Team,
    properties: &Map<String, Value>,
    changes: &mut Changes,
) -> Result<()> {
    let (Some(kind), Some(key)) = (properties.get("$group_type"), properties.get("$group_key"))
    else {
        return Ok(());
    };
    let Some(index) = group_index(database, team, &text(kind)).await? else {
        return Ok(());
    };
    let set = properties
        .get("$group_set")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let (Json(all), version, created): (Json<Value>, i64, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO groups (team_id, type_index, group_key, properties, created_at) \
         VALUES ($1, $2, $3, $4, now()) ON CONFLICT (team_id, type_index, group_key) \
         DO UPDATE SET properties = groups.properties || excluded.properties, version = groups.version + 1 \
         RETURNING properties, version, created_at",
    )
    .bind(team.id)
    .bind(index)
    .bind(text(key))
    .bind(Json(set))
    .fetch_one(database)
    .await?;
    changes.groups.push(json!({
        "team_id": team.id, "type_index": index, "group_key": text(key), "properties": all.to_string(),
        "created_at": micros(created), "version": version, "is_deleted": 0,
    }));
    Ok(())
}

#[derive(sqlx::FromRow, Clone)]
struct Person {
    id: i64,
    uuid: Uuid,
    properties: Json<Map<String, Value>>,
    is_identified: bool,
    version: i64,
    created_at: DateTime<Utc>,
}

async fn find(
    database: &mut PgConnection,
    team: Team,
    distinct_id: &str,
) -> Result<Option<Person>> {
    let person = sqlx::query_as(
        "SELECT p.id, p.uuid, p.properties, p.is_identified, p.version, p.created_at \
         FROM person_distinct_ids d JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
         WHERE d.team_id = $1 AND d.distinct_id = $2",
    )
    .bind(team.id)
    .bind(distinct_id)
    .fetch_optional(database)
    .await?;
    Ok(person)
}

/// Points a distinct id to a person, here and in ClickHouse.
async fn own(
    database: &mut PgConnection,
    team: Team,
    distinct_id: &str,
    person: &Person,
    changes: &mut Changes,
) -> Result<()> {
    let (version,): (i64,) = sqlx::query_as(
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) VALUES ($1, $2, $3) \
         ON CONFLICT (team_id, distinct_id) \
         DO UPDATE SET person_id = excluded.person_id, version = person_distinct_ids.version + 1 \
         RETURNING version",
    )
    .bind(team.id)
    .bind(distinct_id)
    .bind(person.id)
    .fetch_one(database)
    .await?;
    let row = json!({
        "team_id": team.id, "distinct_id": distinct_id, "person_id": person.uuid,
        "version": version, "is_deleted": 0,
    });
    changes.owners.insert((team.id, distinct_id.into()), row);
    Ok(())
}

async fn person(
    database: &mut PgConnection,
    team: Team,
    event: &Event,
    properties: &Map<String, Value>,
    changes: &mut Changes,
    known: &mut Known,
) -> Result<(Uuid, DateTime<Utc>)> {
    let object = |name: &str| properties.get(name).and_then(Value::as_object);
    let other = match event.event.as_str() {
        "$identify" => properties.get("$anon_distinct_id"),
        "$create_alias" | "$merge_dangerously" => properties.get("alias"),
        _ => None,
    };
    let other = other
        .map(text)
        .filter(|other| !other.is_empty() && *other != event.distinct_id);
    let (set, once, unset) = (
        object("$set"),
        object("$set_once"),
        properties.get("$unset"),
    );
    let key = (team.id, event.distinct_id.clone());
    let changes_person =
        set.is_some() || once.is_some() || unset.is_some() || event.event == "$identify";
    if !changes_person
        && other.is_none()
        && let Some(person) = known.get(&key)
    {
        return Ok(*person);
    }
    let mut target = find(database, team, &event.distinct_id).await?;
    let mut changed = false;
    if let Some(other) = &other {
        let source = find(database, team, other).await?;
        match (source, &mut target) {
            (Some(source), None) => {
                own(database, team, &event.distinct_id, &source, changes).await?;
                target = Some(source);
            }
            (Some(source), Some(target)) if source.id != target.id => {
                // An identified person is only merged by $merge_dangerously.
                if !source.is_identified || event.event == "$merge_dangerously" {
                    merge(database, team, source, target, changes).await?;
                    known.clear();
                    changed = true;
                }
            }
            _ => {}
        }
    }
    let mut target = match target {
        Some(target) => target,
        None => {
            let uuid = Uuid::new_v5(
                &Uuid::NAMESPACE_OID,
                format!("{}:{}", team.id, event.distinct_id).as_bytes(),
            );
            let made: Person = sqlx::query_as(
                "INSERT INTO persons (team_id, uuid, properties, created_at) VALUES ($1, $2, $3, $4) \
                 RETURNING id, uuid, properties, is_identified, version, created_at",
            )
            .bind(team.id)
            .bind(uuid)
            .bind(Json(json!({"$creator_event_uuid": event.uuid})))
            .bind(event.timestamp)
            .fetch_one(&mut *database)
            .await?;
            own(database, team, &event.distinct_id, &made, changes).await?;
            changed = true;
            made
        }
    };
    if let Some(other) = &other
        && find(database, team, other).await?.is_none()
    {
        own(database, team, other, &target, changes).await?;
    }
    let before = target.properties.0.clone();
    for (name, value) in once.into_iter().flatten() {
        if !set.is_some_and(|set| set.contains_key(name)) {
            target
                .properties
                .0
                .entry(name)
                .or_insert_with(|| value.clone());
        }
    }
    for name in match unset {
        Some(Value::Array(names)) => names.iter().map(text).collect(),
        Some(Value::Object(names)) => names.keys().cloned().collect(),
        _ => Vec::new(),
    } {
        target.properties.0.remove(&name);
    }
    for (name, value) in set.into_iter().flatten() {
        target.properties.0.insert(name.clone(), value.clone());
    }
    let identified = target.is_identified || other.is_some();
    if changed || identified != target.is_identified || before != target.properties.0 {
        target.is_identified = identified;
        target.version += 1;
        sqlx::query(
            "UPDATE persons SET properties = $1, is_identified = $2, version = $3 WHERE id = $4",
        )
        .bind(&target.properties)
        .bind(identified)
        .bind(target.version)
        .bind(target.id)
        .execute(&mut *database)
        .await?;
        changes
            .persons
            .insert((team.id, target.uuid), person_row(team, &target, false));
    }
    if known.len() >= KNOWN {
        known.clear();
    }
    known.insert(key, (target.uuid, target.created_at));
    Ok((target.uuid, target.created_at))
}

fn person_row(team: Team, person: &Person, deleted: bool) -> Value {
    json!({
        "team_id": team.id, "id": person.uuid,
        "properties": Value::Object(person.properties.0.clone()).to_string(),
        "is_identified": person.is_identified, "created_at": micros(person.created_at),
        "version": person.version + i64::from(deleted), "is_deleted": u8::from(deleted),
    })
}

/// The target survives, and its values win.
async fn merge(
    database: &mut PgConnection,
    team: Team,
    source: Person,
    target: &mut Person,
    changes: &mut Changes,
) -> Result<()> {
    let ids: Vec<(String,)> = sqlx::query_as(
        "SELECT distinct_id FROM person_distinct_ids WHERE team_id = $1 AND person_id = $2",
    )
    .bind(team.id)
    .bind(source.id)
    .fetch_all(&mut *database)
    .await?;
    for (id,) in ids {
        own(database, team, &id, target, changes).await?;
    }
    sqlx::query("DELETE FROM persons WHERE id = $1")
        .bind(source.id)
        .execute(database)
        .await
        .context("merged person")?;
    changes
        .persons
        .insert((team.id, source.uuid), person_row(team, &source, true));
    let mut all = source.properties.0;
    all.extend(std::mem::take(&mut target.properties.0));
    target.properties.0 = all;
    target.created_at = target.created_at.min(source.created_at);
    Ok(())
}
