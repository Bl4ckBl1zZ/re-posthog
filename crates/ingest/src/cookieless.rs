//! Ids for visitors without cookies: a hash with a salt that is thrown away, so that
//! nobody can find out later who it was.
//!
//! The rules are those of PostHog's `cookieless-manager.ts`. A visitor is a hash of
//! address, browser and site. `$identify` starts another visitor, so that a person
//! who logs out is not taken for the one who logged in.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hasher;

use app_core::error::ApiError;
use app_core::event::CapturedEvent;
use app_core::ids::TeamId;
use app_core::log::Offset;
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use siphasher::sip128::{Hasher128, SipHasher24};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::json::{Object, js_string};
use crate::rules::{Rules, Skip};
use crate::window::COOKIELESS;

type Hash = [u8; 16];
type Salts = HashMap<NaiveDate, Hash>;

const SESSION_TIMEOUT_MS: i64 = 30 * 60 * 1000;
/// Events can arrive this long after their day has ended everywhere.
const LATE: Duration = Duration::hours(72);

/// The ids of one event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ids {
    pub distinct_id: String,
    pub device_id: String,
    pub session_id: String,
    /// The event has the common id and gets this one. Else it has a real one.
    pub replace: bool,
}

/// A row of `cookieless_visitors`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Visitor {
    pub team: TeamId,
    day: NaiveDate,
    hash: Hash,
    identifies: i32,
    session: Option<(Uuid, i64)>,
}

/// What the ids of an event are made from.
#[derive(Debug, Clone)]
pub struct Visit {
    offset: Offset,
    team: TeamId,
    day: NaiveDate,
    /// Everything except the count of `$identify`.
    before: String,
    after: String,
    time_ms: i64,
    is_identify: bool,
    is_anonymous: bool,
}

impl Visit {
    pub fn read(
        offset: Offset,
        team: TeamId,
        event: &CapturedEvent,
        properties: &Object<'_>,
        rules: &Rules,
    ) -> Result<Self, Skip> {
        if matches!(event.event.as_str(), "$create_alias" | "$merge_dangerously") {
            return Err(Skip::CookielessUnsupported);
        }
        if !rules.cookieless_enabled {
            return Err(Skip::CookielessDisabled);
        }
        let text = |key: &str| properties.text(key).filter(|text| !text.is_empty());
        let agent = text("$raw_user_agent").ok_or(Skip::CookielessNoUserAgent)?;
        let ip = text("$ip").or(event.ip.map(|ip| ip.to_string()));
        let ip = ip.ok_or(Skip::CookielessNoIp)?;
        let host = text("$host").ok_or(Skip::CookielessNoHost)?;
        let extra = properties
            .get("$cookieless_extra")
            .filter(|raw| *raw != "null");
        let extra: String = extra
            .map(js_string)
            .unwrap_or_default()
            .chars()
            .take(100)
            .collect();
        let zones = [text("$timezone"), Some(rules.timezone.clone())];
        let zone = zones
            .into_iter()
            .flatten()
            .find_map(|zone| zone.parse().ok());
        let day = event
            .timestamp
            .with_timezone(&zone.unwrap_or(chrono_tz::UTC))
            .date_naive();
        if !is_open(day, event.received_at) {
            return Err(Skip::CookielessOutOfRange);
        }
        Ok(Self {
            offset,
            team,
            day,
            before: format!("{team}-{ip}-{}-{agent}-", root_domain(&host)),
            after: format!("-{extra}"),
            time_ms: event.timestamp.timestamp_millis(),
            is_identify: event.event == "$identify",
            is_anonymous: event.distinct_id == COOKIELESS,
        })
    }

    fn hash(&self, salts: &Salts, identifies: i32) -> Hash {
        let salt = salts.get(&self.day).copied().unwrap_or_default();
        let mut hasher = SipHasher24::new_with_key(&salt);
        hasher.write(format!("{}{identifies}{}", self.before, self.after).as_bytes());
        hasher.finish128().as_bytes()
    }
}

/// Whether it is this day somewhere, or was until a while ago.
fn is_open(day: NaiveDate, now: DateTime<Utc>) -> bool {
    let start = day.and_time(chrono::NaiveTime::MIN).and_utc();
    // From UTC+14, with PostHog's margins.
    now >= start - Duration::hours(12) && now < start + Duration::hours(14) + LATE
}

type Key = (TeamId, NaiveDate, Hash);

/// Gives each visit its ids. Also returns the new state of the visitors, which the
/// caller saves with [`save`] when it has kept both.
pub async fn assign(
    postgres: &PgPool,
    visits: &[Visit],
) -> Result<(BTreeMap<Offset, Ids>, Vec<Visitor>), ApiError> {
    if visits.is_empty() {
        return Ok(Default::default());
    }
    let salts = salts(postgres, visits).await?;
    let bases: Vec<Key> = visits
        .iter()
        .map(|v| (v.team, v.day, v.hash(&salts, 0)))
        .collect();
    let mut state = load(postgres, bases.iter().copied().collect()).await?;

    // Which visitor each event belongs to depends on the `$identify` before it.
    let mut own = Vec::with_capacity(visits.len());
    for (visit, base) in visits.iter().zip(&bases) {
        let visitor = state.entry(*base).or_insert_with(|| Visitor::new(*base));
        let count = visitor.identifies;
        let number = if visit.is_identify {
            visitor.identifies += 1;
            count
        } else if visit.is_anonymous {
            count
        } else {
            // Already identified: the one from before that.
            count - 1
        };
        own.push((visit.team, visit.day, visit.hash(&salts, number)));
    }
    let missing = own
        .iter()
        .filter(|key| !state.contains_key(*key))
        .copied()
        .collect();
    state.extend(load(postgres, missing).await?);

    let mut ids = BTreeMap::new();
    for ((visit, base), key) in visits.iter().zip(&bases).zip(own) {
        let visitor = state.entry(key).or_insert_with(|| Visitor::new(key));
        let (session, seen) = match visitor.session {
            Some((id, last)) if visit.time_ms - last <= SESSION_TIMEOUT_MS => (id, visit.time_ms),
            _ => (session_id(visit.time_ms), visit.time_ms),
        };
        visitor.session = Some((session, seen));
        let encode = |hash: Hash| STANDARD_NO_PAD.encode(hash);
        ids.insert(
            visit.offset,
            Ids {
                distinct_id: format!("cookieless_{}", encode(key.2)),
                device_id: format!("cookielessd_{}", encode(base.2)),
                session_id: session.to_string(),
                replace: visit.is_anonymous && !visit.is_identify,
            },
        );
    }
    let mut visitors: Vec<_> = state.into_values().collect();
    visitors.sort_by_key(|v| (v.team, v.day, v.hash));
    Ok((ids, visitors))
}

impl Visitor {
    fn new((team, day, hash): Key) -> Self {
        Self {
            team,
            day,
            hash,
            identifies: 0,
            session: None,
        }
    }
}

fn session_id(time_ms: i64) -> Uuid {
    let bytes: [u8; 10] = rand::random();
    let millis = u64::try_from(time_ms).unwrap_or(0);
    uuid::Builder::from_unix_timestamp_millis(millis, &bytes).into_uuid()
}

/// Makes the salts that are missing.
async fn salts(postgres: &PgPool, visits: &[Visit]) -> Result<Salts, ApiError> {
    let mut days: Vec<NaiveDate> = visits.iter().map(|visit| visit.day).collect();
    days.sort_unstable();
    days.dedup();
    let new: Vec<Vec<u8>> = days
        .iter()
        .map(|_| rand::random::<Hash>().to_vec())
        .collect();
    sqlx::query(
        "INSERT INTO cookieless_salts (day, salt) SELECT * FROM unnest($1::date[], $2::bytea[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(&days)
    .bind(new)
    .execute(postgres)
    .await?;
    let rows = sqlx::query("SELECT day, salt FROM cookieless_salts WHERE day = ANY($1)")
        .bind(&days)
        .fetch_all(postgres)
        .await?;
    let mut salts = Salts::new();
    for row in rows {
        let salt: Vec<u8> = row.try_get("salt")?;
        let salt = salt
            .try_into()
            .map_err(|_| ApiError::internal("a salt has a wrong size"))?;
        salts.insert(row.try_get("day")?, salt);
    }
    if salts.len() < days.len() {
        return Err(ApiError::Unavailable("a salt was deleted just now".into()));
    }
    Ok(salts)
}

async fn load(
    postgres: &PgPool,
    keys: std::collections::BTreeSet<Key>,
) -> Result<HashMap<Key, Visitor>, ApiError> {
    let (mut teams, mut days, mut hashes) = (vec![], vec![], vec![]);
    for (team, day, hash) in &keys {
        teams.push(*team);
        days.push(*day);
        hashes.push(hash.to_vec());
    }
    let rows = sqlx::query(
        "SELECT v.* FROM cookieless_visitors v \
         JOIN unnest($1::bigint[], $2::date[], $3::bytea[]) AS k (team_id, day, visitor) \
         USING (team_id, day, visitor)",
    )
    .bind(teams)
    .bind(days)
    .bind(hashes)
    .fetch_all(postgres)
    .await?;
    let mut state = HashMap::new();
    for row in rows {
        let hash: Vec<u8> = row.try_get("visitor")?;
        let hash = hash
            .try_into()
            .map_err(|_| ApiError::internal("a visitor has a wrong size"))?;
        let mut visitor = Visitor::new((row.try_get("team_id")?, row.try_get("day")?, hash));
        visitor.identifies = row.try_get("identifies")?;
        let seen: Option<DateTime<Utc>> = row.try_get("last_seen_at")?;
        let session: Option<Uuid> = row.try_get("session_id")?;
        visitor.session = session.zip(seen.map(|seen| seen.timestamp_millis()));
        state.insert((visitor.team, visitor.day, visitor.hash), visitor);
    }
    Ok(state)
}

/// Can be repeated for the same batch.
pub async fn save(postgres: &PgPool, batch: &str, visitors: &[Visitor]) -> Result<(), ApiError> {
    if visitors.is_empty() {
        return Ok(());
    }
    let hashes: Vec<Vec<u8>> = visitors.iter().map(|v| v.hash.to_vec()).collect();
    let seen = |v: &Visitor| DateTime::from_timestamp_millis(v.session?.1);
    sqlx::query(
        "INSERT INTO cookieless_visitors \
         (team_id, day, visitor, identifies, session_id, last_seen_at, last_batch) \
         SELECT *, $7 FROM unnest($1::bigint[], $2::date[], $3::bytea[], $4::int[], $5::uuid[], \
         $6::timestamptz[]) \
         ON CONFLICT (team_id, day, visitor) DO UPDATE SET identifies = excluded.identifies, \
         session_id = excluded.session_id, last_seen_at = excluded.last_seen_at, \
         last_batch = excluded.last_batch",
    )
    .bind(visitors.iter().map(|v| v.team).collect::<Vec<_>>())
    .bind(visitors.iter().map(|v| v.day).collect::<Vec<_>>())
    .bind(hashes)
    .bind(visitors.iter().map(|v| v.identifies).collect::<Vec<_>>())
    .bind(
        visitors
            .iter()
            .map(|v| v.session.map(|s| s.0))
            .collect::<Vec<_>>(),
    )
    .bind(visitors.iter().map(seen).collect::<Vec<_>>())
    .bind(batch)
    .execute(postgres)
    .await?;
    Ok(())
}

/// Deletes the salts of days that are over, which makes their ids anonymous.
pub async fn forget(postgres: &PgPool, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
    let mut oldest = now.date_naive();
    while let Some(day) = oldest.pred_opt().filter(|day| is_open(*day, now)) {
        oldest = day;
    }
    for table in ["cookieless_salts", "cookieless_visitors"] {
        let delete = sqlx::AssertSqlSafe(format!("DELETE FROM {table} WHERE day < $1"));
        sqlx::query(delete).bind(oldest).execute(postgres).await?;
    }
    Ok(())
}

/// The part of a host that one owner has, such as `example.co.uk`, with the port.
fn root_domain(host: &str) -> String {
    let rest = host.split_once("://").map_or(host, |(_, rest)| rest);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, rest)| rest);
    if let Ok(ip) = rest.trim_matches(['[', ']']).parse::<std::net::Ipv6Addr>() {
        return format!("[{ip}]");
    }
    let (name, port) = match rest.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (name, port),
        _ => (rest, ""),
    };
    let name = name.to_lowercase();
    let is_ip = name.starts_with('[') || name.parse::<std::net::Ipv4Addr>().is_ok();
    let root = match name.as_str() {
        "localhost" => "127.0.0.1",
        _ if is_ip => &name,
        _ => psl::domain_str(&name).unwrap_or(&name),
    };
    if port.is_empty() {
        root.into()
    } else {
        format!("{root}:{port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_domains() {
        for (host, root) in [
            ("www.example.com", "example.com"),
            ("a.b.example.co.uk", "example.co.uk"),
            ("https://Shop.Example.com/path?q", "example.com"),
            ("example.com:8000", "example.com:8000"),
            ("app.example.com:8000", "example.com:8000"),
            ("localhost:3000", "127.0.0.1:3000"),
            ("192.168.1.7:80", "192.168.1.7:80"),
            ("::1", "[::1]"),
            ("[2001:db8::1]:80", "[2001:db8::1]:80"),
            ("intranet", "intranet"),
            ("", ""),
        ] {
            assert_eq!(root_domain(host), root, "{host}");
        }
    }

    #[test]
    fn a_day_is_open_as_long_as_in_posthog() {
        let now = "2026-06-15T12:00:00Z".parse().unwrap();
        let open = |day: &str| is_open(day.parse().unwrap(), now);
        assert!(open("2026-06-15") && open("2026-06-16") && open("2026-06-14"));
        assert!(open("2026-06-12"));
        assert!(!open("2026-06-11") && !open("2026-06-17"));
    }
}
