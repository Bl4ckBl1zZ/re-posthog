//! Events that another instance has stored, for the migration.

use app_core::clickhouse::{self, ClickHouse};
use app_core::ids::TeamId;
use app_core::persons::PersonMode;
use chrono::{DateTime, Utc};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::json::Object;
use crate::rows::{self, Row, Rows};

/// Large inserts on a slow disk.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

/// Of one insert, unless it is one larger event. ClickHouse needs about twenty times as much
/// for the columns that it takes out of the properties.
const INSERT_BYTES: usize = 16 << 20;

#[derive(Debug, Clone)]
pub struct OldEvent {
    pub team_id: TeamId,
    pub uuid: Uuid,
    pub event: String,
    pub distinct_id: String,
    pub timestamp: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    /// Stored unchanged, also if it is not valid JSON.
    pub properties: String,
    pub elements_chain: String,
    pub person_id: Uuid,
    pub person_created_at: DateTime<Utc>,
    pub person_properties: String,
    pub person_mode: PersonMode,
    pub historical_migration: bool,
}

/// Stores the events with version 0, so that a live event with the same key stays,
/// whichever comes first. Returns those with properties that are not valid JSON.
///
/// The same events with the same `run` are stored once. Of two copies of one event the
/// later one stays, so give a new `run` when the source is read again.
pub async fn import(
    clickhouse: &ClickHouse,
    events: &[OldEvent],
    run: &str,
) -> Result<Vec<Uuid>, clickhouse::Error> {
    let mut broken = vec![];
    let mut rows = Rows::default();
    for event in events {
        let size = event.properties.len() + event.person_properties.len();
        if rows.len() + size > INSERT_BYTES {
            store(clickhouse, std::mem::take(&mut rows), run).await?;
        }
        let properties = Object::parse(&event.properties).unwrap_or_else(|_| {
            broken.push(event.uuid);
            Object::default()
        });
        let text = |key: &str| match properties.get(key) {
            None | Some("null") => String::new(),
            Some(raw) => properties.text(key).unwrap_or_else(|| raw.to_owned()),
        };
        let groups = std::array::from_fn(|index| text(&format!("$group_{index}")));
        rows.push(&Row {
            team_id: event.team_id,
            uuid: event.uuid,
            event: &event.event,
            distinct_id: &event.distinct_id,
            timestamp: event.timestamp,
            version: 0,
            received_at: event.created_at,
            properties: &event.properties,
            elements_chain: &event.elements_chain,
            person_id: event.person_id,
            person_created_at: event.person_created_at,
            person_properties: &event.person_properties,
            person_mode: event.person_mode,
            groups: &groups,
            session_id: &text("$session_id"),
            historical_migration: event.historical_migration,
        });
    }
    store(clickhouse, rows, run).await?;
    Ok(broken)
}

async fn store(clickhouse: &ClickHouse, rows: Rows, run: &str) -> Result<(), clickhouse::Error> {
    if rows.count == 0 {
        return Ok(());
    }
    let data = rows.finish();
    let hash = Sha256::digest(&data);
    let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let token = format!("import:{run}:{hash}");
    // All sessions are made again after a migration.
    // Whether a repeated batch is really there is not looked up for each one: `verify` compares
    // all events, and a new `run` stores them again.
    let stored = rows::insert(clickhouse, data, &token, TIMEOUT, true, false).await;
    stored.map(drop)
}
