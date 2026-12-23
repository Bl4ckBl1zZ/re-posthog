//! Events as they are stored, and what templates see of them.

use std::collections::{BTreeSet, HashMap, HashSet};

use app_core::clickhouse::{self, ClickHouse};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::read_properties;
use app_core::ids::TeamId;
use app_core::json::weight;
use app_core::persons::Properties;
use app_core::teams::{Team, name_of};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};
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

/// An event whose properties are still text. As values they can take a hundred times as much
/// memory, so they are only read for one event at a time, and not kept.
#[derive(Debug)]
pub struct Stored {
    /// Without its properties and those of its person.
    pub event: Event,
    properties: String,
    person_properties: String,
    /// About the memory of both as values.
    weight: usize,
}

/// Of the properties of an event and its person as values, and of those of its groups. Texts
/// count with their length: only millions of small values are so large.
const MOST: usize = 96 << 20;
/// Larger events are read one after the other, in the whole process.
const LIGHT: usize = 4 << 20;
static HEAVY: Semaphore = Semaphore::const_new(1);

impl Stored {
    fn new(event: Event, properties: String, person_properties: String) -> Self {
        Self {
            event,
            weight: weight(&properties) + weight(&person_properties),
            properties,
            person_properties,
        }
    }

    /// Then nobody can [`read`](Self::read) it: it could end the server.
    pub fn is_too_large(&self) -> bool {
        self.weight > MOST
    }

    /// To be held as long as there is what [`read`](Self::read) gave. Never while something
    /// is sent, as others wait.
    pub async fn turn(&self, with_groups: bool) -> Option<SemaphorePermit<'static>> {
        let has_groups = with_groups && self.event.groups.iter().any(|key| !key.is_empty());
        // It is never closed.
        match has_groups || self.weight > LIGHT {
            true => HEAVY.acquire().await.ok(),
            false => None,
        }
    }

    /// The whole event. First see [`is_too_large`](Self::is_too_large) and
    /// [`turn`](Self::turn).
    pub fn read(&self) -> Event {
        Event {
            properties: object(self.properties.clone()),
            person_properties: object(self.person_properties.clone()),
            ..self.event.clone()
        }
    }
}

impl From<Event> for Stored {
    fn from(mut event: Event) -> Self {
        let text = |properties| Value::Object(properties).to_string();
        let properties = text(std::mem::take(&mut event.properties));
        let person_properties = text(std::mem::take(&mut event.person_properties));
        Self::new(event, properties, person_properties)
    }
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

impl From<Row> for Stored {
    fn from(row: Row) -> Self {
        let event = Event {
            uuid: row.uuid,
            event: row.event,
            distinct_id: row.distinct_id,
            timestamp: DateTime::from_timestamp_micros(row.time).unwrap_or_default(),
            properties: Map::new(),
            elements_chain: row.elements_chain,
            person_id: row.person_id,
            person_created_at: DateTime::from_timestamp_millis(row.person_time).unwrap_or_default(),
            person_properties: Map::new(),
            groups: row.groups,
        };
        Self::new(event, row.properties, row.person_properties)
    }
}

/// Uuids in one request.
pub const AT_ONCE: usize = 500;
/// Events up to this size are always loaded: 500 of them have 16 MB.
const SMALL: i64 = 32 << 10;
/// For those that are larger, together. An event can have many megabytes.
const LARGE: i64 = 8 << 20;

#[derive(Default)]
pub struct Loaded {
    pub events: HashMap<Uuid, Stored>,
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
) -> Result<Vec<Stored>, clickhouse::Error> {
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
    // The same event can be stored twice.
    let mut known = HashSet::new();
    let rows = rows.into_iter().map(Stored::from);
    Ok(rows.filter(|one| known.insert(one.event.uuid)).collect())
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

/// What templates see. It takes the event, so that its properties are in memory once.
pub fn globals(
    site: &str,
    team: &Team,
    source: (&str, &str),
    event: Event,
    groups: Value,
) -> Value {
    let project = format!("{site}/project/{}", team.id);
    let (id, name) = source;
    let is_internal = internal::is_internal(&event.event);
    let url = match is_internal {
        true => internal::url(&project, &event),
        false => {
            let time = encoded(&iso(event.timestamp));
            format!("{project}/events/{}/{time}", event.uuid)
        }
    };
    let mut person = json!({
        "id": event.person_id,
        "name": name_of(&team.person_names(), &event.person_properties)
            .unwrap_or_else(|| event.distinct_id.clone()),
        "url": format!("{project}/person/{}", encoded(&event.distinct_id)),
    });
    person["properties"] = event.person_properties.into();
    let mut all = json!({
        "event": {
            "uuid": event.uuid,
            "event": event.event,
            "distinct_id": event.distinct_id,
            "timestamp": iso(event.timestamp),
            "elements_chain": event.elements_chain,
            "url": url,
        },
        "project": {"id": team.id, "url": project},
        "source": {"name": name, "url": format!("{project}/destinations/{id}")},
    });
    all["event"]["properties"] = event.properties.into();
    all["person"] = if is_internal { Value::Null } else { person };
    all["groups"] = groups;
    all
}

/// The groups of the event with their current properties, by their type. `None`: they are too
/// large.
pub async fn groups(
    context: &Context,
    team: &Team,
    event: &Event,
) -> Result<Option<Value>, ApiError> {
    let mut found = Map::new();
    if event.groups.iter().all(String::is_empty) {
        return Ok(Some(found.into()));
    }
    let mut sum = 0;
    let types = context.persons.group_types(team.project_id).await?;
    for (index, key) in event.groups.iter().enumerate() {
        let name = types.iter().find(|(_, at)| usize::from(*at) == index);
        let Some((name, _)) = name.filter(|_| !key.is_empty()) else {
            continue;
        };
        let index = index as u8;
        let properties = context.persons.group_properties(team.id, index, key);
        let properties = Value::from(properties.await?.unwrap_or_default());
        sum += weight(&properties.to_string());
        if sum > MOST {
            return Ok(None);
        }
        let site = &context.config.public_url;
        let url = format!("{site}/project/{}/groups/{index}/{}", team.id, encoded(key));
        let mut group = json!({"id": key, "type": name, "index": index, "url": url});
        group["properties"] = properties;
        found.insert(name.clone(), group);
    }
    Ok(Some(found.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_many_small_values_are_too_large() {
        let is_too_large =
            |properties: String| Stored::new(example(None), properties, "{}".into()).is_too_large();
        let list = |item: &str, bytes: usize| {
            let items = vec![item; bytes / (item.len() + 1)];
            format!(r#"{{"a":[{}]}}"#, items.join(","))
        };
        // The largest event that is taken has 12 MB.
        let most = 12_000_000;
        assert!(!is_too_large(
            json!({"a": "{:,\"\\".repeat(most / 9)}).to_string()
        ));
        assert!(!is_too_large(list("-0.0123456", most)));
        let message = json!({"role": "user", "content": "0123456789".repeat(30)}).to_string();
        assert!(!is_too_large(list(&message, most)));
        assert!(is_too_large(list(r#"{"":1}"#, 1_000_000)));
    }
}
