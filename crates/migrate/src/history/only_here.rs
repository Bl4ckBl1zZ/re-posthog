//! For the way back to the old instance: which events and recordings are only here, and
//! sending these events there, over its public address like any client.

use std::collections::{BTreeMap, HashSet};
use std::io::Write as _;
use std::time::Duration;

use app_core::ids::TeamId;
use app_ingest::StoredEvent;
use chrono::{DateTime, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde::Deserialize;
use uuid::Uuid;

use super::deletes::{Deletes, Facts};
use super::{History, HistoryError, Result, from_micros};

const PAGE: usize = 5_000;
/// Events in one request, and about how large it gets.
const PER_REQUEST: usize = 100;
const REQUEST_BYTES: usize = 2 << 20;
const TIMEOUT: Duration = Duration::from_secs(300);
/// How long the old instance may take until an event that it took can be found.
const STORED: Duration = Duration::from_secs(180);
/// Tries of one request, with 1, 2, 4 ... seconds in between.
const TRIES: u32 = 7;

/// What one environment has only here.
#[derive(Debug, Default)]
pub struct OnlyHere {
    /// Its id here.
    pub team: i64,
    /// The old instance does not have it, so it takes nothing with its token.
    pub is_new: bool,
    pub events: u64,
    /// Not counted in `events`: deleted on request, here or there, so nobody sends them.
    pub deleted: u64,
    pub first: Option<DateTime<Utc>>,
    pub last: Option<DateTime<Utc>>,
    /// The first ones.
    pub examples: Vec<Uuid>,
    /// Recordings of which something is missing there.
    pub recordings: Vec<String>,
}

/// Gets every event and recording that is found: what it is, environment, id and time.
pub type List<'a> = dyn FnMut(&str, i64, &str, Option<DateTime<Utc>>) + Send + 'a;

#[derive(Debug, Deserialize)]
struct Key {
    uuid: Uuid,
    /// Microseconds.
    arrived: i64,
    at: i64,
    distinct_id: String,
    person_id: Uuid,
}

/// By environment here: its id there.
fn environments(history: &History<'_>, all: &[i64]) -> BTreeMap<i64, Option<i64>> {
    let there = history.teams.copied.iter();
    let there: BTreeMap<i64, i64> = there.map(|(there, here)| (here.0, *there)).collect();
    all.iter().map(|id| (*id, there.get(id).copied())).collect()
}

/// Requests to delete that still count: all that were made here, and at the source those since
/// the cutover.
async fn deletes(history: &History<'_>) -> Result<Deletes> {
    let since = sqlx::query_scalar("SELECT closed_at FROM migration_state")
        .fetch_one(&history.postgres)
        .await?;
    Deletes::load(history, since).await
}

pub async fn find(history: &History<'_>, list: &mut List<'_>) -> Result<Vec<OnlyHere>> {
    let deletes = deletes(history).await?;
    let mut found = Vec::new();
    for (here, there) in all_environments(history).await? {
        let mut only = OnlyHere {
            team: here,
            is_new: there.is_none(),
            ..OnlyHere::default()
        };
        for day in days(history, here).await? {
            let ids = (here, there);
            each_missing(history, &deletes, ids, &day, async |keys, deleted| {
                only.deleted += deleted;
                for key in keys {
                    let at = from_micros(key.at);
                    list("event", here, &key.uuid.to_string(), Some(at));
                    only.events += 1;
                    only.first = Some(only.first.map_or(at, |first| first.min(at)));
                    only.last = Some(only.last.map_or(at, |last| last.max(at)));
                    if only.examples.len() < 5 {
                        only.examples.push(key.uuid);
                    }
                }
                Ok(())
            })
            .await?;
        }
        only.recordings = recordings(history, (here, there)).await?;
        for session in &only.recordings {
            list("recording", here, session, None);
        }
        if only.events > 0 || !only.recordings.is_empty() {
            found.push(only);
        }
    }
    Ok(found)
}

pub async fn all_environments(history: &History<'_>) -> Result<BTreeMap<i64, Option<i64>>> {
    let all: Vec<i64> = sqlx::query_scalar("SELECT id FROM teams ORDER BY id")
        .fetch_all(&history.postgres)
        .await?;
    Ok(environments(history, &all))
}

/// Days with events that came here directly.
async fn days(history: &History<'_>, team: i64) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Day {
        day: String,
    }
    let sql = "SELECT DISTINCT toString(toDate(timestamp)) AS day FROM events \
               WHERE team_id = {team:Int64} AND version > 0 ORDER BY day";
    let days = history.clickhouse.statement(sql).param("team", team);
    let days = days.timeout(TIMEOUT).rows::<Day>().await?;
    Ok(days.into_iter().map(|row| row.day).collect())
}

/// Calls `take` with those of one day that the source does not have, in the order in which
/// they arrived, and with the number of those that were deleted.
async fn each_missing(
    history: &History<'_>,
    deletes: &Deletes,
    (here, there): (i64, Option<i64>),
    day: &str,
    mut take: impl AsyncFnMut(Vec<Key>, u64) -> Result<()>,
) -> Result<()> {
    let mut after = (i64::MIN, Uuid::nil());
    loop {
        let rows = history.clickhouse.statement(format!(
            "SELECT uuid, toUnixTimestamp64Micro(created_at) AS arrived, \
             toUnixTimestamp64Micro(timestamp) AS at, distinct_id, person_id FROM events FINAL \
             WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} AND version > 0 \
             AND (arrived, uuid) > ({{after:Int64}}, {{uuid:UUID}}) \
             ORDER BY arrived, uuid LIMIT {PAGE}"
        ));
        let rows = rows
            .param("team", here)
            .param("day", day)
            .param("after", after.0)
            .param("uuid", after.1);
        let mut keys = rows.timeout(TIMEOUT).rows::<Key>().await?;
        let Some(last) = keys.last() else {
            return Ok(());
        };
        after = (last.arrived, last.uuid);
        let is_last = keys.len() < PAGE;
        if let Some(there) = there {
            let known = known(history, there, day, &keys).await?;
            keys.retain(|key| !known.contains(&key.uuid));
        }
        let all = keys.len();
        keys.retain(|key| {
            let facts = Facts {
                // They are known by the environment there.
                team: there.unwrap_or(-1),
                uuid: key.uuid,
                person_id: key.person_id,
                distinct_id: &key.distinct_id,
                timestamp: key.at,
                arrived: Some(key.arrived),
            };
            deletes.reason(&facts).is_none()
        });
        if all > 0 {
            let deleted = (all - keys.len()) as u64;
            take(keys, deleted).await?;
        }
        if is_last {
            return Ok(());
        }
    }
}

/// Those that the source has, whatever name or id it has given them.
async fn known(history: &History<'_>, team: i64, day: &str, keys: &[Key]) -> Result<HashSet<Uuid>> {
    #[derive(Deserialize)]
    struct Row {
        uuid: Uuid,
    }
    let table = history.events()?.path();
    let mut found = HashSet::new();
    for part in keys.chunks(1000) {
        let query = history.source.clickhouse.query(format!(
            "SELECT DISTINCT uuid FROM {table} WHERE team_id = {{team:Int64}} \
             AND toDate(timestamp) BETWEEN toDate({{day:Date}}) - 1 AND toDate({{day:Date}}) + 1 \
             AND uuid IN {{uuids:Array(UUID)}}"
        ));
        let query = query
            .param("team", team)
            .param("day", day)
            .param_array("uuids", part.iter().map(|key| key.uuid.to_string()));
        found.extend(query.all::<Row>().await?.into_iter().map(|row| row.uuid));
    }
    Ok(found)
}

/// Sessions with a part that came here directly, and more snapshots here than there.
async fn recordings(
    history: &History<'_>,
    (here, there): (i64, Option<i64>),
) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        events: i64,
    }
    let ours = history.clickhouse.statement(
        "SELECT session_id AS id, toInt64(sum(event_count)) AS events FROM replay_blocks FINAL \
         WHERE team_id = {team:Int64} AND is_deleted = 0 GROUP BY id \
         HAVING max(version) > 0 ORDER BY id",
    );
    let ours: Vec<Row> = ours.param("team", here).timeout(TIMEOUT).rows().await?;
    let index = history.schema.clickhouse.data("session_replay_events");
    let (Some(there), Some(index)) = (there, index) else {
        return Ok(ours.into_iter().map(|row| row.id).collect());
    };
    let mut missing = Vec::new();
    for part in ours.chunks(500) {
        let query = history.source.clickhouse.query(format!(
            "SELECT session_id AS id, toInt64(sum(event_count)) AS events FROM {} \
             WHERE team_id = {{team:Int64}} AND session_id IN {{ids:Array(String)}} GROUP BY id",
            index.path()
        ));
        let query = query.param("team", there);
        let query = query.param_array("ids", part.iter().map(|row| row.id.as_str()));
        let known: Vec<Row> = query.all().await?;
        let known: BTreeMap<String, i64> = known.into_iter().map(|r| (r.id, r.events)).collect();
        let less = part
            .iter()
            .filter(|row| known.get(&row.id).is_none_or(|events| *events < row.events));
        missing.extend(less.map(|row| row.id.clone()));
    }
    Ok(missing)
}

#[derive(Debug, Default)]
pub struct Sent {
    pub events: u64,
    /// With the status that the old instance gave.
    pub refused: Vec<(Uuid, u16)>,
    /// Of environments that the old instance does not have.
    pub without_environment: u64,
    /// Taken by the old instance, but not found there after some minutes.
    pub not_stored: u64,
}

struct Post<'a> {
    history: &'a History<'a>,
    http: reqwest::Client,
    url: String,
    marker: String,
    token: String,
}

/// Sends all events that are only here, in the order in which they arrived. Can be
/// repeated: what the old instance has by then is not sent again, and an event that it is
/// still storing has the same key there.
pub async fn send(history: &History<'_>) -> Result<Sent> {
    let mirror = history.target.mirror.as_ref().ok_or_else(|| {
        HistoryError::Other(
            "set MIRROR_URL to the address of the old instance and MIRROR_MARKER to the same \
             text as before. A later migration knows the events by it"
                .into(),
        )
    })?;
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let http = http.map_err(|_| HistoryError::Other("cannot make an HTTP client".into()))?;
    let deletes = deletes(history).await?;
    let mut sent = Sent::default();
    for (here, there) in all_environments(history).await? {
        let token: String = sqlx::query_scalar("SELECT api_token FROM teams WHERE id = $1")
            .bind(here)
            .fetch_one(&history.postgres)
            .await?;
        let post = Post {
            history,
            http: http.clone(),
            url: format!("{}/batch/", mirror.url),
            marker: mirror.marker.clone(),
            token,
        };
        for day in days(history, here).await? {
            each_missing(history, &deletes, (here, there), &day, async |keys, _| {
                if there.is_none() {
                    sent.without_environment += keys.len() as u64;
                    return Ok(());
                }
                for part in keys.chunks(PER_REQUEST) {
                    let events = post.read(TeamId(here), &day, part).await?;
                    post.send(events, &mut sent).await?;
                }
                history.say(&format!("{} events sent", sent.events));
                Ok(())
            })
            .await?;
        }
    }
    sent.not_stored = wait(history, &sent).await?;
    Ok(sent)
}

/// Until the old instance has stored what it took. Returns how many are missing then.
async fn wait(history: &History<'_>, sent: &Sent) -> Result<u64> {
    if sent.events == 0 {
        return Ok(0);
    }
    let start = std::time::Instant::now();
    loop {
        let missing = find(history, &mut |_, _, _, _| {}).await?;
        let known = missing.iter().filter(|only| !only.is_new);
        let missing: u64 = known.map(|only| only.events).sum();
        let missing = missing.saturating_sub(sent.refused.len() as u64);
        if missing == 0 || start.elapsed() > STORED {
            return Ok(missing);
        }
        history.source.gate.sleep(Duration::from_secs(2)).await?;
    }
}

impl Post<'_> {
    async fn read(&self, team: TeamId, day: &str, keys: &[Key]) -> Result<Vec<(Uuid, String)>> {
        #[derive(Deserialize)]
        struct Row {
            uuid: Uuid,
            event: String,
            distinct_id: String,
            at: i64,
            properties: String,
            elements_chain: String,
        }
        let rows = self.history.clickhouse.statement(
            "SELECT uuid, event, distinct_id, toUnixTimestamp64Micro(timestamp) AS at, \
             properties, elements_chain FROM events FINAL \
             PREWHERE uuid IN {uuids:Array(UUID)} WHERE team_id = {team:Int64} \
             AND toDate(timestamp) = {day:Date} AND version > 0 \
             ORDER BY created_at, uuid",
        );
        let rows = rows
            .param("team", team)
            .param("day", day)
            .param_array("uuids", keys.iter().map(|key| key.uuid.to_string()))
            .setting(
                "max_block_size",
                self.history.rows_at_once(team, day).await?,
            );
        let rows: Vec<Row> = rows.timeout(TIMEOUT).rows().await?;
        let events = rows.into_iter().filter_map(|row| {
            let event = StoredEvent {
                uuid: row.uuid,
                event: row.event,
                distinct_id: row.distinct_id,
                timestamp: from_micros(row.at),
                properties: row.properties,
                elements_chain: row.elements_chain,
            };
            Some((row.uuid, event.forwarded(&self.marker)?))
        });
        Ok(events.collect())
    }

    async fn send(&self, events: Vec<(Uuid, String)>, sent: &mut Sent) -> Result<()> {
        // Parts still to send, the next one last.
        let mut parts = Vec::new();
        let (mut from, mut size) = (0, 0);
        for (n, (_, json)) in events.iter().enumerate() {
            if size > 0 && size + json.len() > REQUEST_BYTES {
                parts.push(from..n);
                (from, size) = (n, 0);
            }
            size += json.len();
        }
        parts.push(from..events.len());
        parts.reverse();
        while let Some(part) = parts.pop() {
            let list = &events[part.clone()];
            if list.is_empty() {
                continue;
            }
            let texts: Vec<&str> = list.iter().map(|(_, json)| json.as_str()).collect();
            let body = format!(
                "{{\"api_key\":{},\"batch\":[{}]}}",
                serde_json::Value::from(self.token.as_str()),
                texts.join(",")
            );
            match self.post(&body).await? {
                None => {
                    sent.events += list.len() as u64;
                    let uuids: Vec<Uuid> = list.iter().map(|(uuid, _)| *uuid).collect();
                    sqlx::query(
                        "INSERT INTO migration_sent_back SELECT * FROM unnest($1::uuid[]) \
                         ON CONFLICT DO NOTHING",
                    )
                    .bind(uuids)
                    .execute(&self.history.postgres)
                    .await?;
                }
                // One bad event makes it refuse the whole request.
                Some(status) if list.len() > 1 && status != 401 => {
                    let middle = part.start.midpoint(part.end);
                    parts.push(middle..part.end);
                    parts.push(part.start..middle);
                }
                Some(status) => {
                    let refused = list.iter().map(|(uuid, _)| (*uuid, status));
                    sent.refused.extend(refused);
                }
            }
        }
        Ok(())
    }

    /// The status, if the old instance refuses these events for good.
    async fn post(&self, body: &str) -> Result<Option<u16>> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        let packed = encoder.write_all(body.as_bytes());
        let packed = packed.and_then(|()| encoder.finish());
        let packed = packed.map_err(|_| HistoryError::Other("cannot compress a request".into()))?;
        let gate = &self.history.source.gate;
        for attempt in 0..TRIES {
            if attempt > 0 {
                gate.sleep(Duration::from_secs(1 << (attempt - 1))).await?;
            }
            gate.wait().await?;
            let request = self
                .http
                .post(&self.url)
                .header("content-type", "application/json")
                .header("content-encoding", "gzip")
                .header("x-mirrored-by", "yes")
                .body(packed.clone());
            let answer = gate.run(async { Ok(request.send().await) }).await?;
            match answer.map(|answer| answer.status().as_u16()) {
                Ok(200..=299) => return Ok(None),
                Ok(status @ (400 | 401 | 413 | 422)) => return Ok(Some(status)),
                _ => {}
            }
        }
        Err(HistoryError::Other(
            "the old instance takes no events at MIRROR_URL. What it took is there: run the same \
             command again to send the rest"
                .into(),
        ))
    }
}
