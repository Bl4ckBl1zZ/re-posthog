//! Events that somebody asked to erase, there or here. The rules are in 1.9 of
//! `docs/compat/migration`: too narrow brings back erased data, too wide loses data.

use std::collections::{HashMap, HashSet};

use app_core::ids::TeamId;
use app_core::secrets::Secrets;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

use super::{History, HistoryError, Result};
use crate::progress::Severity;

const PER_QUERY: usize = 500;

/// Times are microseconds. Of two requests for the same thing the later one counts, since
/// it covers all that the earlier one does.
#[derive(Default)]
pub struct Deletes {
    /// By environment and person: events that happened and arrived until then.
    persons: HashMap<(i64, Uuid), i64>,
    /// The same for distinct ids that belonged to such a person at that time.
    distinct_ids: HashMap<(i64, String), i64>,
    events: HashSet<(i64, Uuid)>,
    /// `adhoc_events_deletion`: only what had arrived.
    listed: HashMap<(i64, Uuid), i64>,
    /// By environment there: distinct ids that were deleted here, like `distinct_ids`.
    erased: HashMap<i64, Erased>,
}

/// `erased_distinct_ids`, which has the ids only as hashes with a key.
struct Erased {
    secrets: Secrets,
    here: TeamId,
    hashes: HashMap<[u8; 32], i64>,
}

impl Erased {
    fn until(&self, distinct_id: &str) -> Option<i64> {
        // Persons have their ids in this form.
        let id = distinct_id.replace('\0', "\u{fffd}");
        let hash = self.secrets.erased_id_hash(self.here, &id);
        self.hashes.get(&hash).copied()
    }
}

/// What decides whether an event is erased.
pub struct Facts<'a> {
    pub team: i64,
    pub uuid: Uuid,
    pub person_id: Uuid,
    pub distinct_id: &'a str,
    pub timestamp: i64,
    /// `None` if the source does not know it.
    pub arrived: Option<i64>,
}

const PERSON: (Severity, &str) = (Severity::Info, "left out: their person was deleted");
const EVENT: (Severity, &str) = (Severity::Info, "left out: deleted one by one");

fn later<K: std::hash::Hash + Eq>(map: &mut HashMap<K, i64>, key: K, at: i64) {
    let known = map.entry(key).or_insert(at);
    *known = at.max(*known);
}

impl Deletes {
    pub fn reason(&self, event: &Facts<'_>) -> Option<(Severity, &'static str)> {
        let arrived_until = |at: i64| event.arrived.is_none_or(|arrived| arrived <= at);
        let covers = |at: &i64| event.timestamp <= *at && arrived_until(*at);
        let person = self.persons.get(&(event.team, event.person_id));
        let merged = || {
            // Most sources have none, and then no key has to be made.
            if self.distinct_ids.is_empty() {
                return None;
            }
            self.distinct_ids
                .get(&(event.team, event.distinct_id.to_owned()))
        };
        let erased = || self.erased.get(&event.team)?.until(event.distinct_id);
        if person.is_some_and(covers)
            || merged().is_some_and(covers)
            || erased().is_some_and(|at| covers(&at))
        {
            return Some(PERSON);
        }
        let key = (event.team, event.uuid);
        let listed = self.listed.get(&key);
        if self.events.contains(&key) || listed.is_some_and(|at| arrived_until(*at)) {
            return Some(EVENT);
        }
        None
    }

    /// All open requests, and those that were made or finished after `since`: the source
    /// may have erased events that we had read before.
    pub async fn load(history: &History<'_>, since: Option<DateTime<Utc>>) -> Result<Self> {
        let mut all = Self::default();
        all.of_postgres(history, since).await?;
        all.of_list(history, since).await?;
        all.of_target(history).await?;
        Ok(all)
    }

    async fn of_postgres(
        &mut self,
        history: &History<'_>,
        since: Option<DateTime<Utc>>,
    ) -> Result<()> {
        if !history
            .schema
            .main
            .tables
            .contains_key("posthog_asyncdeletion")
        {
            return Ok(());
        }
        let sql = "SELECT deletion_type::bigint, team_id::bigint, key::text, \
             (extract(epoch FROM max(created_at)) * 1000000)::bigint \
             FROM posthog_asyncdeletion WHERE deletion_type IN (1, 5) \
             AND (delete_verified_at IS NULL OR created_at >= $1 OR delete_verified_at >= $1) \
             GROUP BY 1, 2, 3";
        let since = since.unwrap_or(DateTime::<Utc>::MAX_UTC);
        // Postgres has no such year.
        let since = since.min(DateTime::from_timestamp(32_503_680_000, 0).unwrap_or_default());
        let rows: Vec<(i64, i64, String, i64)> = {
            let query = history.source.postgres.query(sql).bind(since);
            query.all().await?
        };
        let mut persons: HashMap<i64, Vec<(Uuid, i64)>> = HashMap::new();
        for (kind, team, key, at) in rows {
            // `check` reports other keys.
            let Ok(key) = Uuid::parse_str(&key) else {
                continue;
            };
            if kind == 5 {
                self.events.insert((team, key));
            } else {
                later(&mut self.persons, (team, key), at);
                persons.entry(team).or_default().push((key, at));
            }
        }
        let Some(overrides) = history
            .schema
            .clickhouse
            .data("person_distinct_id_overrides")
        else {
            return Ok(());
        };
        // Ids that were merged into the person before the request.
        let path = overrides.path();
        let sql = format!(
            "SELECT distinct_id AS id, request.2 AS at FROM {path} ARRAY JOIN \
             arrayZip({{keys:Array(UUID)}}, {{times:Array(Int64)}}) AS request \
             WHERE team_id = {{team:Int64}} AND isValidUTF8(distinct_id) \
             AND distinct_id IN (SELECT distinct_id FROM {path} WHERE team_id = {{team:Int64}} \
             AND person_id IN (SELECT arrayJoin({{keys:Array(UUID)}}))) GROUP BY id, request \
             HAVING argMaxIf(person_id, version, \
             _timestamp <= fromUnixTimestamp64Micro(request.2, 'UTC')) = request.1"
        );
        #[derive(Deserialize)]
        struct Row {
            id: String,
            at: i64,
        }
        for (team, requests) in persons {
            for part in requests.chunks(PER_QUERY) {
                let times: Vec<String> = part.iter().map(|(_, at)| at.to_string()).collect();
                let query = history
                    .source
                    .clickhouse
                    .query(sql.clone())
                    .param("team", team)
                    .param_array("keys", part.iter().map(|(key, _)| key.to_string()))
                    .param("times", format!("[{}]", times.join(",")));
                for row in query.all::<Row>().await? {
                    later(&mut self.distinct_ids, (team, row.id), row.at);
                }
            }
        }
        Ok(())
    }

    async fn of_list(&mut self, history: &History<'_>, since: Option<DateTime<Utc>>) -> Result<()> {
        let Some(list) = history.schema.clickhouse.data("adhoc_events_deletion") else {
            return Ok(());
        };
        #[derive(Deserialize)]
        struct Row {
            team_id: i64,
            uuid: Uuid,
            at: i64,
        }
        // A request that was taken back looks like one that is done. Then its event is
        // still there.
        let done = match history.schema.clickhouse.data("events") {
            Some(events) if since.is_some() && list.has("deleted_at") => format!(
                "OR (max(deleted_at) >= {SINCE} AND uuid NOT IN \
                 (SELECT uuid FROM {} WHERE uuid IN \
                 (SELECT uuid FROM {} WHERE is_deleted = 1 AND deleted_at >= {SINCE})))",
                events.path(),
                list.path()
            ),
            _ => String::new(),
        };
        const SINCE: &str = "fromUnixTimestamp64Micro({since:Int64}, 'UTC')";
        let sql = format!(
            "SELECT team_id, uuid, toUnixTimestamp64Micro(max(created_at)) AS at FROM {} \
             GROUP BY team_id, uuid HAVING max(is_deleted) = 0 {done}",
            list.path()
        );
        let since = since.map_or(0, |since| since.timestamp_micros());
        let rows = history.source.clickhouse.query(sql).param("since", since);
        let rows = rows.max_rows(5_000_000);
        for row in rows.all::<Row>().await? {
            later(&mut self.listed, (row.team_id, row.uuid), row.at);
        }
        Ok(())
    }

    /// Deletes at our side. They are found by the id of the environment there.
    async fn of_target(&mut self, history: &History<'_>) -> Result<()> {
        for (team, here) in &history.teams.copied {
            let persons: Vec<(Uuid, DateTime<Utc>, Vec<String>)> = sqlx::query_as(
                "SELECT person_uuid, requested_at, distinct_ids FROM person_deletions \
                 WHERE team_id = $1 AND delete_events",
            )
            .bind(here)
            .fetch_all(&history.postgres)
            .await?;
            for (person, at, distinct_ids) in persons {
                let at = at.timestamp_micros();
                later(&mut self.persons, (*team, person), at);
                for id in distinct_ids {
                    later(&mut self.distinct_ids, (*team, id), at);
                }
            }
            for (id, at) in erased_ids(history, *here).await? {
                later(&mut self.distinct_ids, (*team, id), at);
            }
            let hashes: Vec<(Vec<u8>, DateTime<Utc>)> = sqlx::query_as(
                "SELECT id_hash, erased_at FROM erased_distinct_ids WHERE team_id = $1",
            )
            .bind(here)
            .fetch_all(&history.postgres)
            .await?;
            let hashes = hashes.into_iter().map(|(hash, at)| {
                let hash = <[u8; 32]>::try_from(hash);
                let hash = hash.map_err(|_| {
                    HistoryError::Other("erased_distinct_ids has a hash of another size".into())
                })?;
                Ok((hash, at.timestamp_micros()))
            });
            let hashes: HashMap<_, _> = hashes.collect::<Result<_>>()?;
            if !hashes.is_empty() {
                let secrets = Secrets::new(&history.target.secret_key.0).map_err(|_| {
                    HistoryError::Other("the target's SECRET_KEY cannot be used".into())
                })?;
                let here = *here;
                let erased = Erased {
                    secrets,
                    here,
                    hashes,
                };
                self.erased.insert(*team, erased);
            }
            let events: Vec<Uuid> =
                sqlx::query_scalar("SELECT event_uuid FROM event_deletions WHERE team_id = $1")
                    .bind(here)
                    .fetch_all(&history.postgres)
                    .await?;
            self.events
                .extend(events.into_iter().map(|uuid| (*team, uuid)));
        }
        Ok(())
    }

    /// Removes copied events that match, for requests that came while they were copied.
    pub async fn apply(&self, history: &History<'_>) -> Result<()> {
        for (team, here) in &history.teams.copied {
            let of_team = |map: &HashMap<(i64, Uuid), i64>| -> Vec<(String, i64)> {
                let mine = map.iter().filter(|((id, _), _)| id == team);
                mine.map(|((_, key), at)| (key.to_string(), *at)).collect()
            };
            let mine = self.distinct_ids.iter().filter(|((id, _), _)| id == team);
            let mut distinct_ids: Vec<_> = mine.map(|((_, key), at)| (key.clone(), *at)).collect();
            if let Some(erased) = self.erased.get(team) {
                distinct_ids.extend(copied_ids(history, erased).await?);
            }
            let events = self.events.iter().filter(|(id, _)| id == team);
            let events = events.map(|(_, key)| (key.to_string(), i64::MAX)).collect();
            let both = "timestamp <= fromUnixTimestamp64Micro(AT, 'UTC') \
                        AND created_at <= fromUnixTimestamp64Micro(AT, 'UTC')";
            let arrived = "created_at <= fromUnixTimestamp64Micro(AT, 'UTC')";
            for (column, kind, condition, keys) in [
                ("person_id", "UUID", both, of_team(&self.persons)),
                ("distinct_id", "String", both, distinct_ids),
                ("uuid", "UUID", "true", events),
                ("uuid", "UUID", arrived, of_team(&self.listed)),
            ] {
                for part in super::fitting(&keys, PER_QUERY, |(key, _)| key) {
                    remove(history, *here, column, kind, condition, part).await?;
                }
            }
        }
        Ok(())
    }
}

/// Distinct ids of persons that were deleted here with their events, and the time of that.
///
/// `person_deletions` forgets the ids as soon as the events are deleted. But events that
/// are copied after that can have a person that was merged into the deleted one at the
/// source, and only the id says so. A deletion also writes each id to `person_overrides`,
/// where it stays while a migration is open.
async fn erased_ids(history: &History<'_>, team: TeamId) -> Result<Vec<(String, i64)>> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        person: Uuid,
        at: i64,
    }
    /// Versions of the source are small numbers, ours are microseconds.
    const OURS: i64 = 1_000_000_000_000_000;
    let deletions: Vec<(Uuid, DateTime<Utc>, bool)> = sqlx::query_as(
        "SELECT person_uuid, requested_at, delete_events FROM person_deletions WHERE team_id = $1",
    )
    .bind(team)
    .fetch_all(&history.postgres)
    .await?;
    let mut persons: HashMap<Uuid, Vec<(i64, bool)>> = HashMap::new();
    for (person, at, with_events) in deletions {
        let of_person = persons.entry(person).or_default();
        of_person.push((at.timestamp_micros(), with_events));
    }
    // Of the others all events stay.
    persons.retain(|_, deletions| deletions.iter().any(|(_, with_events)| *with_events));
    let keys: Vec<Uuid> = persons.keys().copied().collect();
    let mut found = Vec::new();
    for part in keys.chunks(PER_QUERY) {
        let rows = history.clickhouse.statement(
            "SELECT distinct_id AS id, person_id AS person, toInt64(version) AS at \
             FROM person_overrides WHERE team_id = {team:Int64} AND is_deleted = 1 \
             AND version >= {ours:Int64} AND person_id IN {keys:Array(UUID)}",
        );
        let rows = rows
            .param("team", team)
            .param("ours", OURS)
            .param_array("keys", part.iter().map(Uuid::to_string));
        for row in rows.rows::<Row>().await? {
            // The person can have come back and been deleted again. The version is the time
            // of its deletion, but not to the microsecond.
            let of_person = persons.get(&row.person).into_iter().flatten();
            let deletion = of_person.min_by_key(|(at, _)| at.abs_diff(row.at));
            if let Some((at, true)) = deletion {
                found.push((row.id, *at));
            }
        }
    }
    Ok(found)
}

/// Distinct ids of copied events that were deleted here.
async fn copied_ids(history: &History<'_>, erased: &Erased) -> Result<Vec<(String, i64)>> {
    /// In one answer.
    const IDS: u64 = 100_000;
    #[derive(Deserialize)]
    struct Count {
        ids: i64,
    }
    #[derive(Deserialize)]
    struct Row {
        id: String,
    }
    let latest = erased.hashes.values().copied().max().unwrap_or_default();
    let ask = |select: &str, more: &str| {
        let sql = format!(
            "SELECT {select} FROM events WHERE team_id = {{team:Int64}} AND version = 0 \
             AND created_at <= fromUnixTimestamp64Micro({{latest:Int64}}, 'UTC') {more}"
        );
        let ask = history.clickhouse.statement(sql);
        let ask = ask.param("team", erased.here).param("latest", latest);
        ask.timeout(std::time::Duration::from_secs(600))
    };
    let count = ask("toInt64(uniq(distinct_id)) AS ids", "");
    let count = count.rows::<Count>().await?;
    let parts = count.first().map_or(0, |count| count.ids.unsigned_abs()) / IDS + 1;
    let mut found = Vec::new();
    for part in 0..parts {
        let more = format!("AND cityHash64(distinct_id) % {parts} = {part}");
        let rows = ask("DISTINCT distinct_id AS id", &more);
        for row in rows.rows::<Row>().await? {
            if let Some(at) = erased.until(&row.id) {
                found.push((row.id, at));
            }
        }
    }
    Ok(found)
}

async fn remove(
    history: &History<'_>,
    team: TeamId,
    column: &str,
    kind: &str,
    condition: &str,
    keys: &[(String, i64)],
) -> Result<()> {
    let at =
        format!("arrayElement({{times:Array(Int64)}}, indexOf({{keys:Array({kind})}}, {column}))");
    let filter = format!(
        "team_id = {{team:Int64}} AND version = 0 AND {column} IN {{keys:Array({kind})}} AND {}",
        condition.replace("AT", &at)
    );
    let times: Vec<String> = keys.iter().map(|(_, at)| at.to_string()).collect();
    let times = format!("[{}]", times.join(","));
    let time = std::time::Duration::from_secs(600);
    let delete = history
        .clickhouse
        .delete_rows("events", &filter, time, |delete| {
            delete
                .param("team", team)
                .param("times", &times)
                .param_array("keys", keys.iter().map(|(key, _)| key))
        });
    delete.await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_covers_what_happened_and_arrived_before() {
        let (person, uuid) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut deletes = Deletes::default();
        deletes.persons.insert((1, person), 100);
        deletes.distinct_ids.insert((1, "merged".into()), 100);
        deletes.listed.insert((1, uuid), 100);
        let fact = |team, person_id, distinct_id, timestamp, arrived| Facts {
            team,
            uuid: Uuid::nil(),
            person_id,
            distinct_id,
            timestamp,
            arrived,
        };
        let is_deleted = |event| deletes.reason(&event).is_some();
        assert!(is_deleted(fact(1, person, "a", 100, Some(100))));
        assert!(is_deleted(fact(1, person, "a", 100, None)));
        assert!(is_deleted(fact(1, Uuid::nil(), "merged", 1, None)));
        assert!(!is_deleted(fact(2, person, "a", 100, None)));
        assert!(!is_deleted(fact(1, person, "a", 101, None)));
        assert!(!is_deleted(fact(1, person, "a", 1, Some(101))));
        let listed = |arrived| Facts {
            uuid,
            ..fact(1, Uuid::nil(), "a", 1000, arrived)
        };
        assert!(is_deleted(listed(Some(100))));
        assert!(!is_deleted(listed(Some(101))));
        deletes.events.insert((1, uuid));
        assert!(deletes.reason(&listed(Some(101))).is_some());
    }
}
