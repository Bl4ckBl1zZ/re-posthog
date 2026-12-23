//! Rows of the events table in ClickHouse's binary format, which has no text to
//! parse: such an insert cannot fail because of what an event holds.

use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::ids::TeamId;
use app_core::persons::PersonMode;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::retry::Cause as _;

const INSERT: &str = "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, \
    created_at, properties, elements_chain, person_id, person_created_at, person_properties, \
    person_mode, group_0, group_1, group_2, group_3, group_4, session_id, historical_migration, \
    version) FORMAT RowBinary";

/// Marks the sessions of the same rows, so that they are made again from the events: see
/// `crates/persons/src/sessions.rs`. Until then, queries do not read the table of sessions.
const MARK: &str = "INSERT INTO sessions_changed (day, team_id, session_key) \
    SELECT DISTINCT toDate(timestamp), team_id, cityHash64(session_id) FROM input('\
    team_id Int64, uuid UUID, event String, distinct_id String, \
    timestamp DateTime64(6, \\'UTC\\'), created_at DateTime64(6, \\'UTC\\'), properties String, \
    elements_chain String, person_id UUID, person_created_at DateTime64(3, \\'UTC\\'), \
    person_properties String, person_mode Int8, group_0 String, group_1 String, group_2 String, \
    group_3 String, group_4 String, session_id String, historical_migration Bool, \
    version UInt64') WHERE session_id != '' FORMAT RowBinary";

pub struct Row<'a> {
    pub team_id: TeamId,
    pub uuid: Uuid,
    pub event: &'a str,
    pub distinct_id: &'a str,
    pub timestamp: DateTime<Utc>,
    /// The highest one stays. See [`live_version`]; copied rows have 0.
    pub version: u64,
    pub received_at: DateTime<Utc>,
    pub properties: &'a str,
    pub elements_chain: &'a str,
    pub person_id: Uuid,
    pub person_created_at: DateTime<Utc>,
    pub person_properties: &'a str,
    pub person_mode: PersonMode,
    pub groups: &'a [String; 5],
    pub session_id: &'a str,
    pub historical_migration: bool,
}

#[derive(Default)]
pub struct Rows {
    data: Vec<u8>,
    pub count: usize,
}

impl Rows {
    pub fn push(&mut self, row: &Row<'_>) {
        self.count += 1;
        self.integer(row.team_id.0);
        self.uuid(row.uuid);
        self.text(row.event);
        self.text(row.distinct_id);
        self.integer(limited(row.timestamp).timestamp_micros());
        self.integer(limited(row.received_at).timestamp_micros());
        self.text(row.properties);
        self.text(row.elements_chain);
        self.uuid(row.person_id);
        self.integer(limited(row.person_created_at).timestamp_millis());
        self.text(row.person_properties);
        self.data.push(match row.person_mode {
            PersonMode::Full => 0,
            PersonMode::Propertyless => 1,
            PersonMode::ForceUpgrade => 2,
        });
        for group in row.groups {
            self.text(group);
        }
        self.text(row.session_id);
        self.data.push(row.historical_migration.into());
        self.data.extend(row.version.to_le_bytes());
    }

    fn integer(&mut self, value: i64) {
        self.data.extend(value.to_le_bytes());
    }

    fn uuid(&mut self, uuid: Uuid) {
        let (high, low) = uuid.as_u64_pair();
        self.data.extend(high.to_le_bytes());
        self.data.extend(low.to_le_bytes());
    }

    fn text(&mut self, text: &str) {
        let mut length = text.len();
        while length >= 0x80 {
            self.data.push((length & 0x7f) as u8 | 0x80);
            length >>= 7;
        }
        self.data.push(length as u8);
        self.data.extend(text.as_bytes());
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn finish(self) -> Bytes {
        self.data.into()
    }
}

/// The last event received stays. Never 0, which is for copied rows.
pub fn live_version(received_at: DateTime<Utc>) -> u64 {
    let micros = limited(received_at).timestamp_micros();
    u64::try_from(micros).unwrap_or(1).max(1)
}

/// What the table can hold, as in PostHog.
fn limited(time: DateTime<Utc>) -> DateTime<Utc> {
    const FIRST: DateTime<Utc> = DateTime::from_timestamp(-2_208_988_800, 0).unwrap();
    const LAST: DateTime<Utc> = DateTime::from_timestamp(10_413_791_999, 999_999_000).unwrap();
    time.clamp(FIRST, LAST)
}

/// ClickHouse keeps the rows in one block, since they are fewer than its limits. So
/// each month is stored completely or not at all, and the token covers each of them.
///
/// ClickHouse makes the sessions of the rows in the same insert. If that is what fails, a
/// repeated insert does it. If it `is_repeated` and fails again, the events are stored
/// without sessions, which are marked to be made later: sessions never hold up events. Only
/// after that is the insert done, so a crash or an outage in between forgets nothing.
pub async fn insert(
    clickhouse: &ClickHouse,
    rows: Bytes,
    token: &str,
    timeout: Duration,
    is_repeated: bool,
) -> Result<(), clickhouse::Error> {
    let insert = async |without_sessions: u8| {
        let mut insert = clickhouse.statement(INSERT);
        for (name, value) in app_core::schema::INSERT_EVENTS {
            insert = insert.setting(name, value);
        }
        insert
            .setting("materialized_views_ignore_errors", without_sessions)
            .setting("max_insert_threads", 1)
            .timeout(timeout)
            .insert(rows.clone(), Some(token))
            .await
    };
    let Err(error) = insert(0).await else {
        return Ok(());
    };
    if !is_repeated {
        return Err(error);
    }
    insert(1).await?;
    let mark = clickhouse.statement(MARK).timeout(timeout);
    mark.insert(rows.clone(), None).await?;
    let cause = error.reason();
    tracing::warn!(
        cause,
        "events are stored without their sessions, which are made later"
    );
    Ok(())
}
