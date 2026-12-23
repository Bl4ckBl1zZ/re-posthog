//! Events as they are stored, and what templates see of them.

use std::collections::{BTreeSet, HashMap, HashSet};

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::read_properties;
use app_core::ids::TeamId;
use app_core::persons::Properties;
use app_core::teams::Team;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::internal;

/// Where an event is. Its time never changes, so it is found without a search.
#[derive(Debug, Clone, PartialEq, serde::Serialize, Deserialize)]
pub struct EventRef {
    pub uuid: Uuid,
    pub event: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub uuid: Uuid,
    pub event: String,
    pub distinct_id: String,
    pub timestamp: DateTime<Utc>,
    pub properties: Properties,
    pub elements_chain: String,
    pub person_id: Uuid,
    pub person_created_at: DateTime<Utc>,
    /// As of the event.
    pub person_properties: Properties,
    pub groups: [String; 5],
}

#[derive(Deserialize)]
struct Row {
    uuid: Uuid,
    event: String,
    distinct_id: String,
    time: i64,
    properties: String,
    elements_chain: String,
    person_id: Uuid,
    person_time: i64,
    person_properties: String,
    groups: [String; 5],
    /// Bytes of the texts. They are left out if there are more than was asked for.
    size: i64,
}

const COLUMNS: &str = "uuid, event, distinct_id, toInt64(toUnixTimestamp64Micro(timestamp)) AS time, \
     person_id, toInt64(toUnixTimestamp64Milli(person_created_at)) AS person_time, \
     [group_0, group_1, group_2, group_3, group_4] AS groups, \
     toInt64(length(events.properties) + length(events.person_properties) \
         + length(events.elements_chain)) AS size, \
     if(size <= {most:Int64}, events.properties, '') AS properties, \
     if(size <= {most:Int64}, events.person_properties, '') AS person_properties, \
     if(size <= {most:Int64}, events.elements_chain, '') AS elements_chain";

fn object(json: String) -> Properties {
    let json = if json.is_empty() { "{}".into() } else { json };
    RawValue::from_string(json).map_or_else(|_| Map::new(), |json| read_properties(&json))
}

impl From<Row> for Event {
    fn from(row: Row) -> Self {
        Self {
            uuid: row.uuid,
            event: row.event,
            distinct_id: row.distinct_id,
            timestamp: DateTime::from_timestamp_micros(row.time).unwrap_or_default(),
            properties: object(row.properties),
            elements_chain: row.elements_chain,
            person_id: row.person_id,
            person_created_at: DateTime::from_timestamp_millis(row.person_time).unwrap_or_default(),
            person_properties: object(row.person_properties),
            groups: row.groups,
        }
    }
}

/// Uuids in one request.
pub const AT_ONCE: usize = 500;
/// Events up to this size are always loaded: 500 of them have 16 MB.
const SMALL: i64 = 32 << 10;
/// For those that are larger, together. An event can have many megabytes, and takes several
/// times as much once it is read.
const LARGE: i64 = 8 << 20;

#[derive(Default)]
pub struct Loaded {
    pub events: HashMap<Uuid, Event>,
    /// They are stored, but too large to be loaded with the others. Ask again without those
    /// that are done: each call loads at least one.
    pub left: HashSet<Uuid>,
}

/// Those that are stored, by uuid. For up to [`AT_ONCE`].
pub async fn load(
    clickhouse: &ClickHouse,
    team: TeamId,
    refs: &[EventRef],
) -> Result<Loaded, clickhouse::Error> {
    let mut loaded = Loaded::default();
    if refs.is_empty() {
        return Ok(loaded);
    }
    let all: Vec<&EventRef> = refs.iter().collect();
    let mut large = HashMap::new();
    for row in read(clickhouse, team, &all, SMALL).await? {
        if row.size > SMALL {
            large.insert(row.uuid, row.size);
        } else {
            loaded.events.insert(row.uuid, row.into());
        }
    }
    let (mut now, mut size) = (vec![], 0);
    for event in refs {
        // Each once, in the order in which they were asked for.
        let Some(own) = large.remove(&event.uuid) else {
            continue;
        };
        if now.is_empty() || size + own <= LARGE {
            size += own;
            now.push(event);
        } else {
            loaded.left.insert(event.uuid);
        }
    }
    if !now.is_empty() {
        let rows = read(clickhouse, team, &now, i64::MAX).await?;
        let rows = rows.into_iter().map(|row| (row.uuid, row.into()));
        loaded.events.extend(rows);
    }
    Ok(loaded)
}

async fn read(
    clickhouse: &ClickHouse,
    team: TeamId,
    refs: &[&EventRef],
    most: i64,
) -> Result<Vec<Row>, clickhouse::Error> {
    let days: BTreeSet<String> = refs
        .iter()
        .map(|event| event.timestamp.format("%Y-%m-%d").to_string())
        .collect();
    // Dates that the table keeps as others are found by their uuid alone.
    let in_range = refs.iter().all(|event| {
        let year = event.timestamp.format("%Y").to_string().parse::<i32>();
        year.is_ok_and(|year| (1971..2149).contains(&year))
    });
    let days_too = match in_range {
        true => "AND toDate(timestamp) IN {days:Array(Date)}",
        false => "",
    };
    // The texts are left out before anything is sorted, which needs all of it in memory.
    let sql = format!(
        "SELECT * EXCEPT (version) FROM (SELECT {COLUMNS}, version FROM events \
         WHERE team_id = {{team:Int64}} {days_too} AND uuid IN {{uuids:Array(UUID)}}) \
         ORDER BY version DESC LIMIT 1 BY uuid"
    );
    let statement = clickhouse
        .statement(sql)
        .param("team", team)
        .param("most", most)
        .param_array("days", days)
        .param_array("uuids", refs.iter().map(|event| event.uuid.to_string()));
    statement.rows::<Row>().await
}

/// The newest events of the last days with one of these names, for tests. Without very
/// large ones: there are up to 100.
pub async fn latest(
    clickhouse: &ClickHouse,
    team: TeamId,
    names: Option<&BTreeSet<String>>,
) -> Result<Vec<Event>, clickhouse::Error> {
    let names_too = match names {
        Some(_) => "AND event IN {names:Array(String)}",
        None => "",
    };
    let sql = format!(
        "SELECT {COLUMNS} FROM events WHERE team_id = {{team:Int64}} \
         AND toDate(timestamp) >= today() - 7 AND timestamp <= now() + INTERVAL 1 HOUR {names_too} \
         AND size <= {{most:Int64}} \
         ORDER BY toDate(events.timestamp) DESC, events.timestamp DESC LIMIT 100"
    );
    let names = names.into_iter().flatten();
    let statement = clickhouse
        .statement(sql)
        .param("team", team)
        .param("most", LARGE / 32)
        .param_array("names", names);
    let rows = statement.rows::<Row>().await?;
    Ok(rows.into_iter().map(Event::from).collect())
}

/// For a test when there is no event yet.
pub fn example(name: Option<&str>) -> Event {
    let now = Utc::now();
    let properties = json!({"$current_url": "https://example.com/pricing", "$browser": "Firefox",
        "$lib": "web"});
    let person = json!({"email": "ann@example.com", "name": "Ann Example"});
    let object = |value: Value| match value {
        Value::Object(items) => items,
        _ => Map::new(),
    };
    Event {
        uuid: Uuid::new_v4(),
        event: name.unwrap_or("$pageview").to_owned(),
        distinct_id: "example-user".into(),
        timestamp: now,
        properties: object(properties),
        elements_chain: String::new(),
        person_id: Uuid::new_v4(),
        person_created_at: now,
        person_properties: object(person),
        groups: Default::default(),
    }
}

pub fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte.into());
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// As in PostHog: the first of these that the person has.
fn person_name(event: &Event) -> String {
    let names = [
        "email", "Email", "name", "Name", "username", "Username", "UserName",
    ];
    let name = names.iter().find_map(|key| {
        let value = event.person_properties.get(*key)?.as_str()?;
        (!value.trim().is_empty()).then(|| value.to_owned())
    });
    name.unwrap_or_else(|| event.distinct_id.clone())
}

/// Everything besides `groups`.
pub fn globals(site: &str, team: &Team, source: (&str, &str), event: &Event) -> Value {
    let project = format!("{site}/project/{}", team.id);
    let (id, name) = source;
    let is_internal = internal::is_internal(&event.event);
    let url = match is_internal {
        true => internal::url(&project, event),
        false => {
            let time = encoded(&iso(event.timestamp));
            format!("{project}/events/{}/{time}", event.uuid)
        }
    };
    let person = json!({
        "id": event.person_id,
        "name": person_name(event),
        "properties": event.person_properties,
        "url": format!("{project}/person/{}", encoded(&event.distinct_id)),
    });
    json!({
        "event": {
            "uuid": event.uuid,
            "event": event.event,
            "distinct_id": event.distinct_id,
            "timestamp": iso(event.timestamp),
            "properties": event.properties,
            "elements_chain": event.elements_chain,
            "url": url,
        },
        "person": if is_internal { Value::Null } else { person },
        "project": {"id": team.id, "url": project},
        "source": {"name": name, "url": format!("{project}/destinations/{id}")},
        "groups": {},
    })
}

/// The groups of the event with their current properties, by their type.
pub async fn groups(context: &Context, team: &Team, event: &Event) -> Result<Value, ApiError> {
    let mut found = Map::new();
    if event.groups.iter().all(String::is_empty) {
        return Ok(found.into());
    }
    let types = context.persons.group_types(team.project_id).await?;
    for (index, key) in event.groups.iter().enumerate() {
        let name = types.iter().find(|(_, at)| usize::from(*at) == index);
        let Some((name, _)) = name.filter(|_| !key.is_empty()) else {
            continue;
        };
        let index = index as u8;
        let properties = context.persons.group_properties(team.id, index, key);
        let properties = properties.await?.unwrap_or_default();
        let site = &context.config.public_url;
        let url = format!("{site}/project/{}/groups/{index}/{}", team.id, encoded(key));
        found.insert(
            name.clone(),
            json!({"id": key, "type": name, "index": index, "url": url, "properties": properties}),
        );
    }
    Ok(found.into())
}
