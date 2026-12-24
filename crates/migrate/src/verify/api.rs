//! Asks both servers the same over HTTP: the numbers of saved insights, and the results of
//! flags. The old one with a personal API key, if there is one.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Days, NaiveDate, Utc};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use super::Options;
use crate::check::Ctx;
use crate::cli::Say;
use crate::config::{Api, Config};
use crate::copy::CopyError;
use crate::left_out;
use crate::progress::{Progress as _, TargetProgress, Unit, UnitId};
use crate::report::{Found, Section};
use crate::secret::Secret;
use crate::source::SourceError;

/// PostHog waits this long for a query too.
const TIME: Duration = Duration::from_secs(300);
/// More than an answer of an insight ever has.
const MOST_BYTES: usize = 64 << 20;

pub struct Server<'a> {
    http: reqwest::Client,
    api: &'a Api,
}

/// What a server said, without its words: they can hold data.
pub enum Answer {
    Yes(Value),
    No(StatusCode),
    Nothing,
}

impl<'a> Server<'a> {
    pub fn new(api: &'a Api) -> Result<Self, CopyError> {
        // No proxy and no redirects, so that keys go nowhere else.
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIME)
            .build();
        let http = http.map_err(|_| CopyError::Stop("there is no HTTP client".into()))?;
        Ok(Self { http, api })
    }

    /// Whether PostHog answers there. None: nobody does.
    pub async fn is_posthog(&self) -> Option<bool> {
        let request = self.http.get(format!("{}/_preflight/", self.api.url));
        let response = request.send().await.ok()?;
        let body: Value = response.json().await.ok()?;
        body.is_object().then(|| body.get("django").is_some())
    }

    pub async fn post(&self, path: &str, key: Option<&Secret>, body: &Value) -> Answer {
        for wait in [15, 60, 0] {
            let mut request = self.http.post(format!("{}{path}", self.api.url)).json(body);
            if let Some(key) = key {
                request = request.bearer_auth(key.expose());
            }
            let Ok(mut response) = request.send().await else {
                return Answer::Nothing;
            };
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS && wait > 0 {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            if !status.is_success() {
                return Answer::No(status);
            }
            let mut bytes = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if bytes.len() + chunk.len() <= MOST_BYTES => {
                        bytes.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    _ => return Answer::Nothing,
                }
            }
            return serde_json::from_slice(&bytes).map_or(Answer::Nothing, Answer::Yes);
        }
        Answer::No(StatusCode::TOO_MANY_REQUESTS)
    }
}

/// The two servers, if both are what they should be. Otherwise says why not.
pub async fn servers<'a>(
    config: &'a Config,
    section: &mut Section,
) -> Result<Option<(Server<'a>, Server<'a>)>, CopyError> {
    let (Some(old), Some(new)) = (&config.source_api, &config.target_api) else {
        return Ok(None);
    };
    let (old, new) = (Server::new(old)?, Server::new(new)?);
    let wrong = match (old.is_posthog().await, new.is_posthog().await) {
        (Some(true), Some(false)) => return Ok(Some((old, new))),
        (None, _) => "nobody answers at MIGRATE_SOURCE_API_URL",
        (_, None) => "the new instance does not answer at MIGRATE_TARGET_API_URL. Is it running?",
        (Some(false), _) => "MIGRATE_SOURCE_API_URL is not a PostHog. Does its name lead here now?",
        (_, Some(true)) => "MIGRATE_TARGET_API_URL is the old instance",
    };
    section.warn("api", "", wrong, 1);
    Ok(None)
}

/// The first and last day, both whole and over.
pub fn period(options: &Options) -> (NaiveDate, NaiveDate) {
    // The last day can still get events that arrive late.
    let to = options.to.unwrap_or(Utc::now().date_naive() - Days::new(2));
    (options.from.unwrap_or(to - Days::new(29)), to)
}

/// The query without its frame, for exactly this time.
fn closed(query: &Value, (from, to): (NaiveDate, NaiveDate)) -> Option<(Value, bool)> {
    let mut query = query;
    while let Some(inner) = query.get("source").filter(|_| {
        let kind = query["kind"].as_str().unwrap_or_default();
        matches!(
            kind,
            "InsightVizNode" | "DataTableNode" | "DataVisualizationNode" | "BIVisualizationNode"
        )
    }) {
        query = inner;
    }
    let mut query = query.as_object()?.clone();
    let range = json!({
        "date_from": from.to_string(), "date_to": to.to_string(), "explicitDate": false,
    });
    let is_sql = query["kind"] == "HogQLQuery";
    let mut is_closed = true;
    if is_sql {
        let text = query.get("query").and_then(Value::as_str).unwrap_or("");
        is_closed = text.contains("{filters");
        let filters = query.entry("filters").or_insert_with(|| json!({}));
        if filters.is_null() {
            *filters = json!({});
        }
        filters.as_object_mut()?.insert("dateRange".into(), range);
    } else {
        query.insert("dateRange".into(), range);
    }
    // Results of another time.
    query.remove("response");
    Some((Value::Object(query), is_closed))
}

/// Only what is counted, and what it is counted for: names, colours and links differ.
const FIELDS: &[&str] = &[
    "data",
    "count",
    "aggregated_value",
    "values",
    "breakdown",
    "breakdown_value",
    "compare_label",
    "status",
    "order",
    "source",
    "target",
    "value",
    "bins",
    "average_conversion_time",
    "median_conversion_time",
];

/// PostHog subtracts seconds since 1970 as floats, which are 0.00000024 apart in our days. So
/// a time between two events can be off by that, there and not here.
const TIMES: &[&str] = &["average_conversion_time", "median_conversion_time"];
const NEAR_SECONDS: f64 = 0.000_001;

/// What people have sent, or can have: never shown.
const NAMES: &[&str] = &["breakdown", "breakdown_value", "source", "target"];

/// A text for each value that is equal if both servers mean the same. It only says of
/// `TIMES` that they are there.
fn plain(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut parts: Vec<String> = { fields.iter() }
                .filter(|(name, value)| FIELDS.contains(&name.as_str()) && !value.is_null())
                .map(|(name, value)| match value {
                    Value::Number(_) if TIMES.contains(&name.as_str()) => format!("{name}:time"),
                    _ => format!("{name}:{}", plain(value)),
                })
                .collect();
            parts.sort_unstable();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(list) => {
            let parts: Vec<String> = list.iter().map(plain).collect();
            format!("[{}]", parts.join(","))
        }
        // The last digits of sums and averages depend on the order of the rows.
        Value::Number(number) => match number.as_f64() {
            Some(0.0) => "0".into(),
            Some(number) => format!("{number:.8e}"),
            None => number.to_string(),
        },
        other => other.to_string(),
    }
}

/// Whether there is anything in it but noughts, names and empty rows.
fn has_numbers(results: &Value) -> bool {
    const COUNTS: &[&str] = &[
        "data",
        "count",
        "aggregated_value",
        "values",
        "value",
        "bins",
    ];
    match results {
        Value::Object(fields) => COUNTS
            .iter()
            .filter_map(|name| fields.get(*name))
            .any(has_numbers),
        Value::Array(list) => list.iter().any(has_numbers),
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        _ => false,
    }
}

fn is_same_time(there: &Value, here: &Value) -> bool {
    let is_near = |(there, here): (f64, f64)| (there - here).abs() <= NEAR_SECONDS;
    plain(there) == plain(here) || there.as_f64().zip(here.as_f64()).is_some_and(is_near)
}

/// Where two answers differ first, and what is there and here.
type Difference = (String, Value, Value);

/// Numbers that were counted as they are. Of all else only what it is.
fn shown(value: &Value, is_counted: bool) -> Value {
    match value {
        Value::Number(_) if is_counted => value.clone(),
        Value::Number(_) => json!("a number"),
        Value::String(_) => json!("a text"),
        Value::Array(_) => json!("a list"),
        Value::Object(_) => json!("fields"),
        Value::Null => json!("nothing"),
        Value::Bool(_) => json!("yes or no"),
    }
}

/// `is_counted`: in a field that holds numbers of an insight. Rows of SQL can hold anything.
fn difference(there: &Value, here: &Value, at: &str, is_counted: bool) -> Option<Difference> {
    match (there, here) {
        (Value::Object(old), Value::Object(new)) => FIELDS.iter().find_map(|name| {
            let old = old.get(*name).unwrap_or(&Value::Null);
            let new = new.get(*name).unwrap_or(&Value::Null);
            if TIMES.contains(name) && is_same_time(old, new) {
                return None;
            }
            difference(old, new, &format!("{at}.{name}"), !NAMES.contains(name))
        }),
        (Value::Array(old), Value::Array(new)) if old.len() != new.len() => {
            Some((format!("{at}.length"), json!(old.len()), json!(new.len())))
        }
        (Value::Array(old), Value::Array(new)) => { old.iter().zip(new).enumerate() }
            .find_map(|(n, (old, new))| difference(old, new, &format!("{at}[{n}]"), is_counted)),
        _ if plain(there) == plain(here) => None,
        _ => Some((
            at.to_owned(),
            shown(there, is_counted),
            shown(here, is_counted),
        )),
    }
}

/// The first difference of two answers. The order of rows or series does not count: it is
/// open where numbers are equal.
fn compare(there: &Value, here: &Value) -> Option<Difference> {
    let (Value::Array(old), Value::Array(new)) = (there, here) else {
        return difference(there, here, "results", false);
    };
    if old.len() != new.len() {
        return difference(there, here, "results", false);
    }
    let mut open: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for row in new {
        open.entry(plain(row)).or_default().push(row);
    }
    let mut alone = Vec::new();
    for (n, row) in old.iter().enumerate() {
        let alike = open.get_mut(&plain(row));
        let found = alike.and_then(|rows| {
            let same = rows
                .iter()
                .position(|new| difference(row, new, "", false).is_none())?;
            Some(rows.swap_remove(same))
        });
        if found.is_none() {
            alone.push((n, row));
        }
    }
    let (n, row) = *alone.first()?;
    let left: Vec<&Value> = open.into_values().flatten().collect();
    // The same series, if it is there.
    let is_same = |new: &&&Value| {
        let names = [
            "breakdown",
            "breakdown_value",
            "compare_label",
            "status",
            "order",
        ];
        let names = names.iter().chain(&["source", "target"]);
        row.is_object() && { names }.all(|name| plain(&row[*name]) == plain(&new[*name]))
    };
    let at = format!("results[{n}]");
    let new = left.iter().find(is_same).or(left.first());
    // It has found no partner, so it differs whatever is left.
    new.and_then(|new| difference(row, new, &at, false))
        .or_else(|| Some((at, json!("a row"), json!("no such row"))))
}

/// A saved insight of the new instance.
#[derive(sqlx::FromRow)]
pub struct Saved {
    pub team_id: i64,
    pub id: i64,
    pub kind: String,
    pub query: Value,
    pub name: String,
    /// The conversion lost a part of it, so equal numbers would be an accident.
    pub is_incomplete: bool,
    pub lost: Option<Value>,
}

/// Where the last result of each insight stays, for a run that cannot ask the servers.
const LAST: (&str, &str) = ("verify insights", "last");

/// What a comparison has said about one insight.
#[derive(Clone, Serialize, Deserialize)]
struct Last {
    /// Hash of the query, and whether it lost a part. With another it is worthless.
    query: String,
    how: String,
    at: DateTime<Utc>,
    from: NaiveDate,
    to: NaiveDate,
}

fn hash(saved: &Saved) -> String {
    let text = format!("{} {}", saved.is_incomplete, saved.query);
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Results that become a finding. The other one is `equal`.
const HOW: [&str; 6] = [
    "other",
    "fails",
    "open",
    "empty",
    "incomplete, other",
    "incomplete, same",
];

/// Puts the last result of each insight that has no new one into `found`. Gives back
/// those that have never been compared with this query.
fn remember(
    last: &BTreeMap<i64, Last>,
    hashes: &BTreeMap<i64, String>,
    missing: Vec<i64>,
    found: &mut BTreeMap<&str, Vec<i64>>,
    section: &mut Section,
) -> Vec<i64> {
    let mut used: Vec<&Last> = Vec::new();
    let mut never = Vec::new();
    for id in missing {
        let known = last.get(&id).filter(|l| hashes.get(&id) == Some(&l.query));
        let Some(known) = known else {
            never.push(id);
            continue;
        };
        if let Some(how) = HOW.into_iter().find(|how| *how == known.how) {
            found.entry(how).or_default().push(id);
        }
        used.push(known);
    }
    if let Some(oldest) = used.iter().min_by_key(|last| last.at) {
        let equal = used.iter().filter(|last| last.how == "equal").count();
        let at = oldest.at.format("%Y-%m-%d %H:%M UTC").to_string();
        section.fact("last comparison", at);
        let days = format!("{} to {}", oldest.from, oldest.to);
        section.fact("days of the last comparison", days);
        section.fact(
            "equal in the last comparison",
            format!("{equal} of {}", used.len()),
        );
        let reason = "were not compared again. What the last comparison has found is reported \
                      here, with its time above. It says nothing about what changed later";
        section.info("insight numbers", "", reason, used.len() as i64);
    }
    never
}

pub async fn insights(
    ctx: &Ctx<'_>,
    target: &TargetProgress,
    options: &Options,
    saved: Vec<Saved>,
    section: &mut Section,
    say: &Say,
) -> Result<(), CopyError> {
    const ENTITY: &str = "insight numbers";
    let names = &ctx.config.left_out_events;
    let actions = left_out::actions(ctx, names).await?;
    let is_less = |row: &Saved| left_out::used_in(&row.query, names, &actions).is_some();
    let (less, saved): (Vec<Saved>, Vec<Saved>) = saved.into_iter().partition(is_less);
    let reason = "were not compared: they count events that are left out on the user's order \
                  (MIGRATE_LEAVE_OUT_EVENTS), so they show less than at the source. `migrate check` \
                  lists them by name";
    section.warn(ENTITY, "", reason, Found::of(less.iter().map(|row| row.id)));
    let count = saved.len();
    let keys = ctx
        .config
        .source_api
        .as_ref()
        .zip(ctx.config.target_api.as_ref());
    let keys = keys.and_then(|(old, new)| Some((old.key.as_ref()?, new.key.as_ref()?)));
    let servers = match keys {
        Some(_) => servers(ctx.config, section).await?,
        None => None,
    };
    let id = UnitId::new(LAST.0, LAST.1);
    let last = target.unit(&id).await?.and_then(|unit| unit.cursor);
    let mut last: BTreeMap<i64, Last> = last
        .and_then(|last| serde_json::from_value(last).ok())
        .unwrap_or_default();
    let hashes: BTreeMap<i64, String> = { saved.iter() }.map(|row| (row.id, hash(row))).collect();
    let mut found: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    let (Some((old, new)), Some((old_key, new_key))) = (servers, keys) else {
        let config = ctx.config;
        let has_key = |api: &Option<Api>| api.as_ref().is_some_and(|api| api.key.is_some());
        let reason = if config.source_api.is_none() {
            "were not compared: that needs MIGRATE_SOURCE_API_URL, the address of the old server, \
             and MIGRATE_SOURCE_API_KEY, a personal API key of the old instance"
        } else if !has_key(&config.source_api) {
            "were not compared: that needs MIGRATE_SOURCE_API_KEY, a personal API key of the old \
             instance"
        } else if !has_key(&config.target_api) {
            "were not compared: that needs MIGRATE_TARGET_API_URL, the address of this instance"
        } else {
            "were not compared: that needs both servers. The finding \"api\" says what is wrong \
             with one of them"
        };
        let missing = saved.iter().map(|row| row.id).collect();
        let never = remember(&last, &hashes, missing, &mut found, section);
        section.warn(ENTITY, "", reason, never.len() as i64);
        report(section, found);
        return Ok(());
    };
    // The old instance answers a query as it was saved there.
    let there: Vec<(i64, Option<String>)> = if ctx.schema.has("posthog_dashboarditem", "query") {
        let sql = "SELECT id::bigint, query::text FROM posthog_dashboarditem \
                   WHERE query IS NOT NULL AND id = ANY($1)";
        let ids: Vec<i64> = saved.iter().map(|row| row.id).collect();
        ctx.pg("posthog_dashboarditem", sql).bind(ids).all().await?
    } else {
        Vec::new()
    };
    let there: BTreeMap<i64, Value> = { there.into_iter() }
        .filter_map(|(id, text)| Some((id, serde_json::from_str(&text?).ok()?)))
        .filter(|(_, query): &(i64, Value)| query.is_object())
        .collect();
    let period = period(options);
    section.fact("compared from", period.0.to_string());
    section.fact("compared to", period.1.to_string());
    let mut kinds: BTreeMap<String, [i64; 4]> = BTreeMap::new();
    let now = Utc::now();
    let mut first = Vec::new();
    for (n, saved) in saved.into_iter().enumerate() {
        let Saved {
            team_id: team,
            id,
            kind,
            query,
            is_incomplete,
            ..
        } = saved;
        if n > 0 && n % 20 == 0 {
            say(&format!("{n} of {count} insights"));
        }
        let row = kinds.entry(kind.clone()).or_default();
        row[0] += 1;
        let Some((ours, is_closed)) = closed(&query, period) else {
            found.entry("query").or_default().push(id);
            continue;
        };
        let theirs = { there.get(&id) }.and_then(|query| Some(closed(query, period)?.0));
        let theirs = theirs.unwrap_or_else(|| ours.clone());
        let path = format!("/api/environments/{team}/query/");
        let body = |query: Value| json!({"query": query, "refresh": "force_blocking"});
        let (theirs, ours) = (body(theirs), body(ours));
        ctx.source.gate.wait().await?;
        let before = old.post(&path, Some(old_key), &theirs);
        let before = cancellable(ctx, before).await?;
        let after = new.post(&path, Some(new_key), &ours);
        let after = cancellable(ctx, after).await?;
        let mut keep = |how: &str| {
            let new = Last {
                query: hashes[&id].clone(),
                how: how.to_owned(),
                at: now,
                from: period.0,
                to: period.1,
            };
            last.insert(id, new);
        };
        let what = match (before, after) {
            (Answer::Yes(before), Answer::Yes(after)) if is_incomplete => {
                match compare(&before["results"], &after["results"]) {
                    None => "incomplete, same",
                    Some(_) => "incomplete, other",
                }
            }
            (Answer::Yes(_), _) if is_incomplete => "incomplete, other",
            (Answer::Yes(before), Answer::Yes(after)) => {
                row[1] += 1;
                let is_filled = has_numbers(&before["results"]) || has_numbers(&after["results"]);
                row[3] += i64::from(is_filled);
                let differs = compare(&before["results"], &after["results"]);
                if differs.is_none() {
                    row[2] += 1;
                    keep(if is_filled { "equal" } else { "empty" });
                    if is_filled {
                        continue;
                    }
                    found.entry("empty").or_default().push(id);
                    continue;
                }
                first.extend(
                    differs.map(|(at, there, here)| {
                        vec![json!(id), json!(kind), json!(at), there, here]
                    }),
                );
                if is_closed { "other" } else { "open" }
            }
            (Answer::Yes(_), _) => "fails",
            (Answer::No(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), _) => "right",
            _ => "there",
        };
        if HOW.contains(&what) {
            keep(what);
        }
        found.entry(what).or_default().push(id);
    }
    let unit = Unit {
        cursor: serde_json::to_value(&last).ok(),
        completed_at: Some(now),
        ..Unit::default()
    };
    target.save(&id, &unit, "verify", &[]).await?;
    for what in ["right", "there"] {
        let missing = found.remove(what).unwrap_or_default();
        let never = remember(&last, &hashes, missing, &mut found, section);
        found.insert(what, never);
    }
    if !first.is_empty() {
        let columns = ["insight", "kind", "where", "there", "here"];
        section.table("First difference of an insight", &columns, first);
    }
    report(section, found);
    let rows = kinds
        .into_iter()
        .map(|(kind, [all, compared, equal, filled])| {
            vec![
                json!(kind),
                json!(all),
                json!(compared),
                json!(equal),
                json!(filled),
            ]
        });
    let columns = ["kind", "insights", "compared", "equal", "not empty"];
    section.table("Numbers of insights", &columns, rows.collect());
    Ok(())
}

fn report(section: &mut Section, mut found: BTreeMap<&str, Vec<i64>>) {
    const ENTITY: &str = "insight numbers";
    let differ = [
        ("other", "other numbers"),
        ("fails", "works there, fails here"),
        ("open", "other rows, without a closed time"),
    ];
    let differ = differ.into_iter().filter_map(|(what, text)| {
        let list = found.get(what)?;
        Some(vec![json!(text), json!(list)])
    });
    let differ: Vec<Vec<Value>> = differ.collect();
    if !differ.is_empty() {
        section.table("Insights that differ", &["how", "ids"], differ);
    }
    let mut take = |what: &str| Found::of(found.remove(what).unwrap_or_default());
    let reason = "give other numbers than at the source for the same closed time. Is the history \
                  of events copied for it?";
    section.block(ENTITY, "", reason, take("other"));
    let reason = "work at the source and fail here";
    section.block(ENTITY, "", reason, take("fails"));
    let reason = "are equal, but empty on both sides, which proves nothing. Compare a time that \
                  has events for them, with --from and --to";
    section.warn(ENTITY, "", reason, take("empty"));
    let reason = "lost a part in the move, and give other numbers than at the source or none";
    section.warn(ENTITY, "", reason, take("incomplete, other"));
    let reason = "lost a part in the move. Their numbers are those of the source for this time, \
                  which does not count as equal";
    section.warn(ENTITY, "", reason, take("incomplete, same"));
    let reason = "with SQL that has no `{filters}` give other rows than at the source. They can \
                  ask for the time until now, so this can be right";
    section.warn(ENTITY, "", reason, take("open"));
    let reason = "were not compared: the personal API key may not read them at the source";
    section.warn(ENTITY, "", reason, take("right"));
    let reason = "were not compared: the source gives no answer to them";
    section.warn(ENTITY, "", reason, take("there"));
    let reason = "were not compared: they have no query";
    section.info(ENTITY, "", reason, take("query"));
}

/// Ends when the person at the terminal does.
async fn cancellable(
    ctx: &Ctx<'_>,
    answer: impl Future<Output = Answer>,
) -> Result<Answer, SourceError> {
    ctx.source.gate.run(async { Ok(answer.await) }).await
}

/// What the old server says about a flag, and why.
pub struct OldFlag {
    pub result: Value,
    pub reason: String,
}

/// Results of flags at the old server by key. None: no use.
pub async fn old_flags(
    ctx: &Ctx<'_>,
    old: &Server<'_>,
    token: &str,
    distinct_id: &str,
    groups: &Map<String, Value>,
) -> Result<Option<BTreeMap<String, OldFlag>>, CopyError> {
    // About five in a second at most.
    ctx.source.gate.wait().await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // No `$anon_distinct_id`: with it the server would keep values for the person.
    let body = json!({
        "token": token, "distinct_id": distinct_id, "$device_id": distinct_id,
        "groups": groups, "geoip_disable": true,
    });
    let answer = cancellable(ctx, old.post("/flags/?v=2", None, &body)).await?;
    let Answer::Yes(answer) = answer else {
        return Ok(None);
    };
    if answer["errorsWhileComputingFlags"] == true {
        return Ok(None);
    }
    let flags = answer["flags"].as_object();
    Ok(flags.map(|flags| {
        // One that failed says off, which is no result.
        let flags = flags.iter().filter(|(_, flag)| flag["failed"] != true);
        let flags = flags.map(|(key, flag)| {
            let payload = &flag["metadata"]["payload"];
            let known = OldFlag {
                result: result(flag["enabled"] == true, flag["variant"].as_str(), payload),
                reason: flag["reason"]["code"].as_str().unwrap_or("").to_owned(),
            };
            (key.clone(), known)
        });
        flags.collect()
    }))
}

/// Payloads are JSON in a text or not, by version.
pub fn result(enabled: bool, variant: Option<&str>, payload: &Value) -> Value {
    let inner = payload
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok());
    json!([enabled, variant, inner.unwrap_or_else(|| payload.clone())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noughts_are_empty() {
        for empty in [
            json!([]),
            json!([{"data": [0, 0.0], "count": 0, "label": "Signups", "breakdown_value": "a", "order": 1}]),
            json!([[null, 0]]),
        ] {
            assert!(!has_numbers(&empty), "{empty}");
        }
        for full in [
            json!([{"data": [0, 1]}]),
            json!([{"values": [{"count": 2}]}]),
            json!([[{"count": 3, "order": 0}]]),
            json!([["a", 0]]),
        ] {
            assert!(has_numbers(&full), "{full}");
        }
    }

    #[test]
    fn only_numbers_count() {
        let there = json!([
            {"data": [1, 2.0], "label": "Signups", "breakdown_value": "a", "action": {"id": 1}},
            {"data": [0.1 + 0.2, 0], "breakdown_value": "b"},
        ]);
        let here = json!([
            {"data": [0.3, 0.0], "breakdown_value": "b", "filter": null},
            {"data": [1.0, 2], "label": "Other", "breakdown_value": "a"},
        ]);
        assert_eq!(compare(&there, &here), None);
        let other = json!([{"data": [1, 3], "breakdown_value": "a"}, there[1].clone()]);
        // The same series, though others stand in between.
        let differs = compare(&there, &other);
        assert_eq!(
            differs,
            Some(("results[0].data[1]".into(), json!(2.0), json!(3)))
        );
        // Rows of SQL and breakdowns can hold what people have sent.
        let differs = compare(&json!([["a", 1]]), &json!([["a", 2]]));
        let hidden = (json!("a number"), json!("a number"));
        assert_eq!(differs, Some(("results[0][1]".into(), hidden.0, hidden.1)));
        let of = |name: &str| json!([{"breakdown_value": [name], "count": 1}]);
        let text = format!(
            "{:?}",
            compare(&of("ann@example.com"), &of("bob@example.com"))
        );
        assert!(text.contains("breakdown_value[0]") && !text.contains("example.com"));
        let differs = compare(&json!([["a"], ["a"]]), &json!([["a"], ["b"]]));
        assert!(differs.is_some(), "a row that is there twice");
        assert_eq!(
            compare(&json!([[1]]), &json!([[1], [2]])),
            Some(("results.length".into(), json!(1), json!(2)))
        );
    }

    #[test]
    fn times_can_be_off_by_what_a_float_is() {
        let funnel = |count: i64, median: Value| {
            json!([
                {"count": 469, "order": 0, "median_conversion_time": null},
                {"count": count, "order": 1, "average_conversion_time": 10_629.965_5,
                    "median_conversion_time": median},
            ])
        };
        let there = funnel(443, json!(52.675_999_879_837_036));
        assert_eq!(compare(&there, &funnel(443, json!(52.676))), None);
        let at = |field: &str| format!("results[1].{field}");
        let there = funnel(443, json!(52.677));
        assert_eq!(
            compare(&there, &funnel(443, json!(52.676))),
            Some((at("median_conversion_time"), json!(52.677), json!(52.676)))
        );
        assert_eq!(
            compare(&there, &funnel(442, json!(52.677))),
            Some((at("count"), json!(443), json!(442)))
        );
        assert!(compare(&there, &funnel(443, Value::Null)).is_some());
        // With a breakdown, and as the only answer of time to convert.
        let one = |time: f64| json!({"bins": [[52, 1]], "average_conversion_time": time});
        assert_eq!(compare(&one(52.676), &one(52.675_999_88)), None);
        assert!(compare(&one(52.676), &one(52.677)).is_some());
        let (a, b) = (json!([[one(52.676)]]), json!([[one(52.675_999_88)]]));
        assert_eq!(compare(&a, &b), None);
        // Nothing else gets this room.
        let (a, b) = (
            json!([{"count": 52.676}]),
            json!([{"count": 52.675_999_88}]),
        );
        assert!(compare(&a, &b).is_some());
    }

    #[test]
    fn every_query_gets_the_same_time() {
        let day = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
        let period = (day(1), day(31));
        let saved = json!({"kind": "InsightVizNode", "source": {
            "kind": "TrendsQuery", "series": [], "dateRange": {"date_from": "-7d"}}});
        let (query, is_closed) = closed(&saved, period).unwrap();
        assert!(is_closed);
        assert_eq!(query["kind"], "TrendsQuery");
        assert_eq!(query["dateRange"]["date_to"], "2026-01-31");
        let sql = |text: &str| {
            json!({"kind": "DataVisualizationNode", "source": {
            "kind": "HogQLQuery", "query": text}})
        };
        let (query, is_closed) = closed(&sql("SELECT 1 WHERE {filters}"), period).unwrap();
        assert!(is_closed);
        assert_eq!(query["filters"]["dateRange"]["date_from"], "2026-01-01");
        assert!(!closed(&sql("SELECT now()"), period).unwrap().1);
        assert!(closed(&Value::Null, period).is_none());
    }
}
