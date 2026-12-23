//! Asks both servers the same over HTTP: the numbers of saved insights, and the results of
//! flags. The old one with a personal API key, if there is one.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{Days, NaiveDate, Utc};
use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use super::Options;
use crate::check::Ctx;
use crate::cli::Say;
use crate::config::{Api, Config};
use crate::copy::CopyError;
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

/// A text for each value that is equal if both servers mean the same.
fn plain(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut parts: Vec<String> = { fields.iter() }
                .filter(|(name, value)| FIELDS.contains(&name.as_str()) && !value.is_null())
                .map(|(name, value)| format!("{name}:{}", plain(value)))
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

/// The rows or series without their order, which is open where numbers are equal.
fn numbers(results: &Value) -> Vec<String> {
    let mut parts: Vec<String> = match results {
        Value::Array(list) => list.iter().map(plain).collect(),
        other => vec![plain(other)],
    };
    parts.sort_unstable();
    parts
}

/// Saved insights: environment, number, kind and query of the new instance.
pub type Saved = (i64, i64, String, Value);

pub async fn insights(
    ctx: &Ctx<'_>,
    options: &Options,
    saved: Vec<Saved>,
    section: &mut Section,
    say: &Say,
) -> Result<(), CopyError> {
    const ENTITY: &str = "insight numbers";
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
    let (Some((old, new)), Some((old_key, new_key))) = (servers, keys) else {
        let reason = "were not compared: that needs MIGRATE_SOURCE_API_URL and \
                      MIGRATE_SOURCE_API_KEY, a personal API key of the old instance";
        section.warn(ENTITY, "", reason, count as i64);
        return Ok(());
    };
    // The old instance answers a query as it was saved there.
    let there: Vec<(i64, Option<String>)> = if ctx.schema.has("posthog_dashboarditem", "query") {
        let sql = "SELECT id::bigint, query::text FROM posthog_dashboarditem \
                   WHERE query IS NOT NULL AND id = ANY($1)";
        let ids: Vec<i64> = saved.iter().map(|(_, id, ..)| *id).collect();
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
    let mut found: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for (n, (team, id, kind, query)) in saved.into_iter().enumerate() {
        if n > 0 && n % 20 == 0 {
            say(&format!("{n} of {count} insights"));
        }
        let row = kinds.entry(kind).or_default();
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
        let what = match (before, after) {
            (Answer::Yes(before), Answer::Yes(after)) => {
                row[1] += 1;
                let is_filled = has_numbers(&before["results"]) || has_numbers(&after["results"]);
                row[3] += i64::from(is_filled);
                if numbers(&before["results"]) == numbers(&after["results"]) {
                    row[2] += 1;
                    if is_filled {
                        continue;
                    }
                    found.entry("empty").or_default().push(id);
                    continue;
                }
                if is_closed { "other" } else { "open" }
            }
            (Answer::Yes(_), _) => "fails",
            (Answer::No(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), _) => "right",
            _ => "there",
        };
        found.entry(what).or_default().push(id);
    }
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
    let reason = "with SQL that has no `{filters}` give other rows than at the source. They can \
                  ask for the time until now, so this can be right";
    section.warn(ENTITY, "", reason, take("open"));
    let reason = "were not compared: the personal API key may not read them at the source";
    section.warn(ENTITY, "", reason, take("right"));
    let reason = "were not compared: the source gives no answer to them";
    section.warn(ENTITY, "", reason, take("there"));
    let reason = "were not compared: they have no query";
    section.info(ENTITY, "", reason, take("query"));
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
        assert_eq!(numbers(&there), numbers(&here));
        let other = json!([{"data": [1, 3], "breakdown_value": "a"}, there[1].clone()]);
        assert_ne!(numbers(&there), numbers(&other));
        assert_ne!(numbers(&json!([["a", 1]])), numbers(&json!([["a", 2]])));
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
