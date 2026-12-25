//! Rows of the events table in ClickHouse's binary format, which has no text to
//! parse: such an insert cannot fail because of what an event holds.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::ids::TeamId;
use app_core::persons::PersonMode;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::Deserialize;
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
///
/// `may_be_known`: this token may have been sent before, also by the process before this one.
/// ClickHouse writes a token to its file just before the rows are in place. Killed in between,
/// it takes the repeated insert for one that it has, and says that all is well. So what is
/// really there is looked up then, and the rest is stored without a token.
///
/// Returns whether the sessions were made too.
pub async fn insert(
    clickhouse: &ClickHouse,
    rows: Bytes,
    token: &str,
    timeout: Duration,
    is_repeated: bool,
    may_be_known: bool,
) -> Result<bool, clickhouse::Error> {
    let has_sessions = store(clickhouse, &rows, Some(token), timeout, is_repeated).await?;
    if !may_be_known {
        return Ok(has_sessions);
    }
    let missing = missing(clickhouse, &rows, timeout).await?;
    if missing.count == 0 {
        return Ok(has_sessions);
    }
    tracing::warn!(
        count = missing.count,
        "ClickHouse knew the token of these events but did not have them; they are stored again"
    );
    let rest = store(clickhouse, &missing.finish(), None, timeout, is_repeated).await?;
    Ok(has_sessions && rest)
}

async fn store(
    clickhouse: &ClickHouse,
    rows: &Bytes,
    token: Option<&str>,
    timeout: Duration,
    is_repeated: bool,
) -> Result<bool, clickhouse::Error> {
    let insert = async |without_sessions: u8| {
        let mut insert = clickhouse.statement(INSERT);
        for (name, value) in app_core::schema::INSERT_EVENTS {
            insert = insert.setting(name, value);
        }
        if token.is_none() {
            // Otherwise the rows themselves are the token, with the same gap.
            insert = insert.setting("deduplicate_insert", "disable");
        }
        insert
            .setting("materialized_views_ignore_errors", without_sessions)
            .setting("max_insert_threads", 1)
            .timeout(timeout)
            .insert(rows.clone(), token)
            .await
    };
    let Err(error) = insert(0).await else {
        return Ok(true);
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
    Ok(false)
}

/// Events that are looked up in one query.
const LOOK_UP: usize = 1_000;

const DAY_MICROS: i64 = 86_400_000_000;

/// What makes two rows the same event, and which of them stays.
#[derive(Debug, PartialEq)]
struct Known<'a> {
    team: i64,
    uuid: Uuid,
    event: &'a [u8],
    distinct_id: &'a [u8],
    micros: i64,
    version: u64,
    /// Where the whole row is.
    range: Range<usize>,
}

/// The rows that the table does not have, not even in a later version.
async fn missing(
    clickhouse: &ClickHouse,
    rows: &[u8],
    timeout: Duration,
) -> Result<Rows, clickhouse::Error> {
    #[derive(Deserialize)]
    struct Found {
        team: String,
        uuid: Uuid,
        event: String,
        distinct_id: String,
        micros: String,
        version: String,
    }
    let mut known = read(rows);
    known.sort_by_key(|row| (row.team, row.micros));
    let mut missing = Rows::default();
    for some in known.chunks(LOOK_UP) {
        let list = |items: BTreeSet<String>| Vec::from_iter(items).join(",");
        let teams = list(some.iter().map(|row| row.team.to_string()).collect());
        let uuids = list(some.iter().map(|row| format!("'{}'", row.uuid)).collect());
        let day = |row: &Known| {
            let micros = row.micros.div_euclid(DAY_MICROS) * DAY_MICROS;
            // As the table does it, since a `Date` cannot be before 1970.
            format!("toDate(fromUnixTimestamp64Micro(toInt64({micros}), 'UTC'))")
        };
        // Single days, or one very old event would have the whole time since then read.
        let days = list(some.iter().map(day).collect());
        // All of it are numbers and uuids.
        let sql = format!(
            "SELECT toString(team_id) AS team, uuid, event, distinct_id, \
             toString(toUnixTimestamp64Micro(timestamp)) AS micros, toString(version) AS version \
             FROM events PREWHERE team_id IN ({teams}) AND toDate(timestamp) IN ({days}) \
             AND uuid IN ({uuids})"
        );
        let found = clickhouse.statement(sql).setting("max_threads", 2);
        let found: Vec<Found> = found.timeout(timeout).rows().await?;
        let mut versions = HashMap::new();
        for row in &found {
            let (Ok(team), Ok(micros), Ok(version)) = (
                row.team.parse::<i64>(),
                row.micros.parse::<i64>(),
                row.version.parse::<u64>(),
            ) else {
                continue;
            };
            let day = micros.div_euclid(DAY_MICROS);
            let key = (
                team,
                day,
                row.uuid,
                row.event.as_bytes(),
                row.distinct_id.as_bytes(),
            );
            let highest = versions.entry(key).or_insert(version);
            *highest = version.max(*highest);
        }
        for row in some {
            let day = row.micros.div_euclid(DAY_MICROS);
            let key = (row.team, day, row.uuid, row.event, row.distinct_id);
            if versions
                .get(&key)
                .is_none_or(|version| *version < row.version)
            {
                missing.data.extend_from_slice(&rows[row.range.clone()]);
                missing.count += 1;
            }
        }
    }
    Ok(missing)
}

/// The rows that [`Rows::push`] wrote.
fn read(rows: &[u8]) -> Vec<Known<'_>> {
    let mut rest = Rest(rows);
    let mut known = vec![];
    while !rest.0.is_empty() {
        let start = rows.len() - rest.0.len();
        let Some(row) = rest.row(start, rows.len()) else {
            tracing::error!("rows of events cannot be read again");
            break;
        };
        known.push(row);
    }
    known
}

struct Rest<'a>(&'a [u8]);

impl<'a> Rest<'a> {
    /// In the order of [`Rows::push`].
    fn row(&mut self, start: usize, end: usize) -> Option<Known<'a>> {
        let team = i64::from_le_bytes(self.fixed()?);
        let high = u64::from_le_bytes(self.fixed()?);
        let low = u64::from_le_bytes(self.fixed()?);
        let event = self.text()?;
        let distinct_id = self.text()?;
        let micros = i64::from_le_bytes(self.fixed()?);
        self.take(8)?;
        self.text()?;
        self.text()?;
        self.take(16 + 8)?;
        self.text()?;
        self.take(1)?;
        for _ in 0..6 {
            self.text()?;
        }
        self.take(1)?;
        let version = u64::from_le_bytes(self.fixed()?);
        Some(Known {
            team,
            uuid: Uuid::from_u64_pair(high, low),
            event,
            distinct_id,
            micros,
            version,
            range: start..end - self.0.len(),
        })
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let (mut length, mut shift) = (0, 0);
        loop {
            let [byte] = self.fixed()?;
            length |= usize::from(byte & 0x7f).checked_shl(shift)?;
            shift += 7;
            if byte < 0x80 {
                return self.take(length);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_can_be_read_again() {
        let time = DateTime::from_timestamp(1_700_000_000, 5_000).unwrap();
        let long = "ä".repeat(10_000);
        let groups: [String; 5] = std::array::from_fn(|n| "g".repeat(n * 100));
        let row = |n: u128, distinct_id: &'static str| Row {
            team_id: TeamId(7),
            uuid: Uuid::from_u128(n << 64 | 3),
            event: "",
            distinct_id,
            timestamp: time,
            version: n as u64,
            received_at: time,
            properties: &long,
            elements_chain: "a",
            person_id: Uuid::nil(),
            person_created_at: time,
            person_properties: "{}",
            person_mode: PersonMode::Full,
            groups: &groups,
            session_id: "s",
            historical_migration: true,
        };
        let (mut both, mut second) = (Rows::default(), Rows::default());
        both.push(&row(1, "a"));
        both.push(&row(2, "é"));
        second.push(&row(2, "é"));
        let known = read(&both.data);
        assert_eq!(known.len(), 2);
        let last = &known[1];
        assert_eq!(both.data[last.range.clone()], second.data);
        assert_eq!(known[0].range, 0..last.range.start);
        assert_eq!((last.team, last.version), (7, 2));
        assert_eq!(last.uuid, Uuid::from_u128(2 << 64 | 3));
        assert_eq!((last.event, last.distinct_id), (&b""[..], "é".as_bytes()));
        assert_eq!(last.micros, time.timestamp_micros());
    }
}
