//! Compares what the server acknowledged with what its query API shows.
//!
//! One query returns counts and sums per thousand events. Only where these differ
//! from the ledger are single events read, so checking millions stays cheap.
//! Exit code: 0 all events are there exactly once, 1 they are not, 2 not checked.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use app_tests::events::{Sender, event_json, snapshot_text, time_of};
use app_tests::ledger::{self, Kind, State};
use clap::Parser;
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

/// Events per group of the first query.
const GROUP: u64 = 1000;
/// Groups read event by event in one query: at most 50,000 rows with duplicates.
const GROUPS_AT_ONCE: usize = 20;
/// Events whose whole content is compared, spread evenly over the run.
const COMPARED: u64 = 20_000;
const COMPARED_AT_ONCE: u64 = 2_000;
/// The server corrects the clock of the SDK, and takes the way there for a wrong clock.
const REQUEST_MS: i64 = 21_000;
/// Differences listed in the report, by kind.
const LISTED: usize = 50;

#[derive(Parser)]
struct Options {
    #[arg(long)]
    url: String,
    /// Id of the environment.
    #[arg(long)]
    team: u64,
    /// Personal API key.
    #[arg(long, env = "API_KEY")]
    api_key: String,
    #[arg(long)]
    run: String,
    /// Public token, which browsers also send as a property.
    #[arg(long)]
    token: String,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    #[arg(long)]
    ledger: PathBuf,
    #[arg(long)]
    report: PathBuf,
    /// Seconds until every acknowledged event must be visible.
    #[arg(long, default_value_t = 60)]
    settle: u64,
    /// Seconds to wait before looking again for late duplicates and events that
    /// disappear.
    #[arg(long, default_value_t = 5)]
    again: u64,
    /// How far the clock of the server was moved during the run. Times may differ by as
    /// much, and what was sent again meanwhile may be on two days.
    #[arg(long, default_value_t = 0)]
    clock_ms: i64,
}

struct Sent {
    acknowledged: bool,
    uuid: Uuid,
}

#[derive(Default)]
struct Findings {
    missing: BTreeSet<u64>,
    doubled: BTreeMap<u64, u64>,
    /// Not sent by this run, or stored under another uuid.
    foreign: BTreeSet<String>,
    open_but_stored: u64,
    visible: u64,
}

impl Findings {
    fn clean(&self) -> bool {
        self.missing.is_empty() && self.doubled.is_empty() && self.foreign.is_empty()
    }
}

struct Checker {
    options: Options,
    http: reqwest::Client,
    events: HashMap<u64, Sent>,
    /// By recording.
    replays: BTreeMap<u64, Vec<Sent>>,
    /// Whether each pair of merged persons was acknowledged.
    pairs: BTreeMap<u64, bool>,
    sender: Sender,
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let code = match run().await {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "loadcheck: not checked: {error:#}");
            2
        }
    };
    std::process::exit(code);
}

async fn run() -> Result<bool> {
    let options = Options::parse();
    ensure!(
        options
            .run
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-'),
        "a run id has only letters, digits and `-`"
    );
    let mut events = HashMap::new();
    let mut replays: BTreeMap<u64, Vec<Sent>> = BTreeMap::new();
    let mut pairs = BTreeMap::new();
    for entry in ledger::read(&options.ledger).context("ledger")? {
        let sent = Sent {
            acknowledged: entry.state == State::Acknowledged,
            uuid: entry.uuid,
        };
        match entry.kind {
            Kind::Event => ensure!(
                events.insert(entry.number, sent).is_none(),
                "event {} twice in the ledger",
                entry.number
            ),
            Kind::Replay => replays.entry(entry.number).or_default().push(sent),
            Kind::Pair => {
                pairs.insert(entry.number, sent.acknowledged);
            }
        }
    }
    let sender = Sender {
        run: options.run.clone(),
        token: options.token.clone(),
        seed: options.seed,
    };
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    let checker = Checker {
        options,
        http,
        events,
        replays,
        pairs,
        sender,
    };
    let begin = Instant::now();
    let deadline = begin + Duration::from_secs(checker.options.settle);
    let mut last_error = None;
    let (mut found, mut recordings) = loop {
        let complete = match checker.look().await {
            Ok(both) if both.0.missing.is_empty() && both.1.missing.is_empty() => break both,
            Ok(both) => Some(both),
            Err(error) => {
                last_error = Some(error);
                None
            }
        };
        if Instant::now() >= deadline {
            match (complete, last_error) {
                (Some(both), _) => break both,
                (None, Some(error)) => return Err(error),
                (None, None) => bail!("no answer"),
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let settled = begin.elapsed().as_secs_f64();
    if found.clean() && recordings.clean() {
        tokio::time::sleep(Duration::from_secs(checker.options.again)).await;
        (found, recordings) = checker.look().await.context("second look")?;
    }
    // Persons and the texts of recordings may take as long as events to settle.
    let (wrong, compared) = loop {
        let wrong = checker.look_at_content().await.context("content")?;
        if wrong.0.is_empty() || Instant::now() >= deadline {
            break wrong;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    };
    let ok = found.clean() && recordings.clean() && wrong.is_empty();
    let acknowledged = checker
        .events
        .values()
        .filter(|sent| sent.acknowledged)
        .count();
    let report = json!({
        "ok": ok,
        "acknowledged": acknowledged,
        "sent": checker.events.len(),
        "seconds_until_visible": settled,
        "events": checker.describe(&found, |number| checker.events.get(number).map(|sent| sent.uuid)),
        // A recording has many uploads, so its number says which one it is.
        "replays": checker.describe(&recordings, |_| None),
        "compared": compared,
        "wrong_count": wrong.len(),
        "wrong": wrong.iter().take(LISTED).collect::<Vec<_>>(),
    });
    std::fs::write(&checker.options.report, serde_json::to_vec_pretty(&report)?)?;
    writeln!(
        std::io::stdout(),
        "loadcheck: {} of {acknowledged} acknowledged events, missing {}, doubled {}, foreign {}; recordings: missing {}, doubled {}, foreign {}; visible after {settled:.1} s; {} compared in full, {} pairs of persons, {} differences",
        found.visible,
        found.missing.len(),
        found.doubled.len(),
        found.foreign.len(),
        recordings.missing.len(),
        recordings.doubled.len(),
        recordings.foreign.len(),
        compared,
        checker.pairs.len(),
        wrong.len(),
    )?;
    Ok(ok)
}

impl Checker {
    async fn look(&self) -> Result<(Findings, Findings)> {
        Ok((self.look_at_events().await?, self.look_at_replays().await?))
    }

    async fn query(&self, sql: &str) -> Result<Vec<Vec<Value>>> {
        let options = &self.options;
        let response = self
            .http
            .post(format!(
                "{}/api/environments/{}/query/",
                options.url, options.team
            ))
            .bearer_auth(&options.api_key)
            .json(&json!({
                "query": {"kind": "HogQLQuery", "query": sql},
                "refresh": "force_blocking",
            }))
            .send()
            .await?;
        let status = response.status();
        let body = response.text().await?;
        ensure!(
            status.is_success(),
            "query API answered {status}: {}",
            body.chars().take(500).collect::<String>()
        );
        let parsed: Value = serde_json::from_str(&body)?;
        serde_json::from_value(parsed["results"].clone()).context("results")
    }

    /// One row per thousand numbers: number, rows, uuids, sum of numbers, wrong
    /// uuids. Values must equal what the ledger gives for acknowledged events.
    async fn look_at_events(&self) -> Result<Findings> {
        let run = &self.options.run;
        let groups = 1 + self.events.keys().max().copied().unwrap_or(0) / GROUP;
        ensure!(groups < 50_000, "more than 50 million events in one ledger");
        let rows = self
            .query(&format!(
                "SELECT intDiv(toInt(properties.lt_seq), {GROUP}) AS part, count() AS rows, \
                 uniqExact(uuid) AS uuids, sum(toInt(properties.lt_seq)) AS numbers, \
                 countIf(toString(uuid) != properties.lt_uuid) AS wrong \
                 FROM events WHERE properties.lt_run = '{run}' GROUP BY part ORDER BY part LIMIT 50000"
            ))
            .await?;
        let mut wanted: HashMap<u64, [u64; 4]> = HashMap::new();
        for number in self
            .events
            .iter()
            .filter(|(_, sent)| sent.acknowledged)
            .map(|(number, _)| number)
        {
            let part = wanted.entry(number / GROUP).or_default();
            part[0] += 1;
            part[1] += 1;
            part[2] += number;
        }
        let mut findings = Findings::default();
        let mut differ: BTreeSet<u64> = wanted.keys().copied().collect();
        for row in &rows {
            let number = |index: usize| -> Result<u64> {
                let value = row.get(index).context("short row")?;
                let text = value.as_str().and_then(|text| text.parse().ok());
                value
                    .as_u64()
                    .or(text)
                    .with_context(|| format!("not a number: {value}"))
            };
            let part = number(0)?;
            let got = [number(1)?, number(2)?, number(3)?, number(4)?];
            if wanted.get(&part) == Some(&got) {
                differ.remove(&part);
                findings.visible += got[0];
            } else {
                differ.insert(part);
            }
        }
        let differ: Vec<_> = differ.into_iter().collect();
        for parts in differ.chunks(GROUPS_AT_ONCE) {
            self.compare(parts, &mut findings).await?;
        }
        Ok(findings)
    }

    async fn compare(&self, parts: &[u64], findings: &mut Findings) -> Result<()> {
        let list: Vec<_> = parts.iter().map(u64::to_string).collect();
        let rows = if self.options.clock_ms > 0 {
            "count() - uniqExact(toDate(timestamp)) + 1"
        } else {
            "count()"
        };
        let rows = self
            .query(&format!(
                "SELECT toInt(properties.lt_seq) AS number, toString(uuid) AS id, {rows} AS rows \
                 FROM events WHERE properties.lt_run = '{}' \
                 AND intDiv(toInt(properties.lt_seq), {GROUP}) IN ({}) \
                 GROUP BY number, id ORDER BY number LIMIT 50000",
                self.options.run,
                list.join(", ")
            ))
            .await?;
        let mut seen: HashMap<u64, u64> = HashMap::new();
        for row in &rows {
            let [number, id, count] = row.as_slice() else {
                bail!("unexpected row")
            };
            let (Some(number), Some(id), Some(count)) =
                (number.as_u64(), id.as_str(), count.as_u64())
            else {
                bail!("unexpected row {row:?}")
            };
            match self.events.get(&number) {
                Some(sent) if id == sent.uuid.to_string() => {
                    *seen.entry(number).or_default() += count;
                }
                _ => {
                    findings.foreign.insert(format!("{number}: {id}"));
                }
            }
        }
        let parts: HashSet<_> = parts.iter().copied().collect();
        for (number, sent) in self
            .events
            .iter()
            .filter(|(number, _)| parts.contains(&(*number / GROUP)))
        {
            findings.judge(
                *number,
                sent.acknowledged,
                seen.get(number).copied().unwrap_or(0),
            );
        }
        Ok(())
    }

    /// Every upload holds its own uuid in a custom event.
    async fn look_at_replays(&self) -> Result<Findings> {
        let mut findings = Findings::default();
        for (recording, uploads) in &self.replays {
            let body = self.recording(*recording).await?.unwrap_or_default();
            let mut seen: HashMap<String, u64> = HashMap::new();
            for line in body.lines() {
                let (_, event): (String, Value) = serde_json::from_str(line)?;
                mark(&event, &mut seen);
            }
            for sent in uploads {
                let count = seen.remove(&sent.uuid.to_string()).unwrap_or(0);
                findings.judge(*recording, sent.acknowledged, count);
            }
            findings.foreign.extend(seen.into_keys());
        }
        Ok(findings)
    }

    fn describe(&self, findings: &Findings, uuid: impl Fn(&u64) -> Option<Uuid>) -> Value {
        let id = |number: &u64| match uuid(number) {
            Some(uuid) => json!({"number": number, "uuid": uuid}),
            None => json!({"number": number}),
        };
        json!({
            "visible": findings.visible,
            "missing_count": findings.missing.len(),
            "missing": findings.missing.iter().take(LISTED).map(id).collect::<Vec<_>>(),
            "doubled_count": findings.doubled.len(),
            "doubled": findings.doubled.iter().take(LISTED).collect::<Vec<_>>(),
            "foreign_count": findings.foreign.len(),
            "foreign": findings.foreign.iter().take(LISTED).collect::<Vec<_>>(),
            "stored_without_acknowledgement": findings.open_but_stored,
        })
    }
}

impl Findings {
    fn judge(&mut self, number: u64, acknowledged: bool, count: u64) {
        match (acknowledged, count) {
            (true, 0) => {
                self.missing.insert(number);
            }
            (true, 1) => self.visible += 1,
            // Refused, or the answer got lost. The SDK would send it again.
            (false, 1) => self.open_but_stored += 1,
            (false, 0) => {}
            (_, more) => {
                self.doubled.insert(number, more);
            }
        }
    }
}

/// Every upload holds `{"tag": "lt_upload", "payload": {"uuid": ...}}`.
fn mark(event: &Value, seen: &mut HashMap<String, u64>) {
    let data = &event["data"];
    if let Some(uuid) = data["payload"]["uuid"]
        .as_str()
        .filter(|_| data["tag"] == "lt_upload")
    {
        *seen.entry(uuid.into()).or_default() += 1;
    }
}

/// What the server may store without having been sent.
fn may_be_added(name: &str) -> bool {
    name.starts_with("$geoip_") || matches!(name, "$ip" | "$sent_at" | "$set" | "$set_once")
}

/// One stored event against the one that was sent, in words. Empty: equal.
fn differences(sent: &Value, stored: &Stored, uuid: Uuid, may_move: i64) -> Vec<String> {
    let mut wrong = Vec::new();
    let own = sent["properties"].as_object().cloned().unwrap_or_default();
    let browser = own["$lib"] == "web";
    let distinct_id = if browser {
        &own["distinct_id"]
    } else {
        &sent["distinct_id"]
    };
    let chain = own.get("$elements_chain").and_then(Value::as_str);
    for (what, sent, stored) in [
        ("name", sent["event"].as_str(), &stored.event),
        ("distinct id", distinct_id.as_str(), &stored.distinct_id),
        (
            "elements chain",
            Some(chain.unwrap_or_default()),
            &stored.chain,
        ),
    ] {
        if sent != Some(stored.as_str()) {
            wrong.push(format!("{what} {sent:?} became {stored:?}"));
        }
    }
    for (name, value) in &own {
        if matches!(name.as_str(), "$elements_chain" | "$process_person_profile") {
            continue;
        }
        let got = stored.properties.get(name);
        // The server may add person properties that it takes from the event.
        let same = match (name.as_str(), value, got) {
            ("$set", Value::Object(all), Some(got)) => {
                all.iter().all(|(key, value)| got.get(key) == Some(value))
            }
            _ => got == Some(value),
        };
        if !same {
            wrong.push(format!("property {name}: {value} became {got:?}"));
        }
    }
    for name in stored.properties.keys() {
        if !own.contains_key(name) && !may_be_added(name) {
            wrong.push(format!("property {name} was added"));
        }
    }
    let apart = (stored.at_ms - time_of(uuid).timestamp_millis()).abs();
    if apart > may_move {
        wrong.push(format!("the time moved by {apart} ms"));
    }
    wrong
}

struct Stored {
    event: String,
    distinct_id: String,
    at_ms: i64,
    chain: String,
    properties: serde_json::Map<String, Value>,
}

impl Checker {
    /// What differs, and how many events were compared.
    async fn look_at_content(&self) -> Result<(Vec<String>, u64)> {
        let (mut wrong, compared) = self.compare_events().await?;
        wrong.extend(self.compare_persons().await?);
        wrong.extend(self.compare_pairs().await?);
        wrong.extend(self.compare_recordings().await?);
        Ok((wrong, compared))
    }

    async fn compare_events(&self) -> Result<(Vec<String>, u64)> {
        let run = &self.options.run;
        let end = 1 + self.events.keys().max().copied().unwrap_or(0);
        let every = end.div_ceil(COMPARED);
        let (mut wrong, mut compared) = (Vec::new(), 0);
        let may_move = REQUEST_MS + self.options.clock_ms;
        for start in (0..end).step_by((COMPARED_AT_ONCE * every) as usize) {
            let until = start + COMPARED_AT_ONCE * every;
            let rows = self
                .query(&format!(
                    "SELECT toInt(properties.lt_seq) AS number, event, distinct_id, \
                     toUnixTimestamp64Milli(timestamp) AS at, elements_chain, properties \
                     FROM events WHERE properties.lt_run = '{run}' AND number >= {start} \
                     AND number < {until} AND modulo(number, {every}) = 0 LIMIT 50000"
                ))
                .await?;
            for row in rows {
                let [number, event, distinct_id, at, chain, properties] = row.as_slice() else {
                    bail!("unexpected row")
                };
                let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
                let number = number.as_u64().context("number")?;
                let stored = Stored {
                    event: text(event),
                    distinct_id: text(distinct_id),
                    at_ms: at.as_i64().context("time")?,
                    chain: text(chain),
                    properties: match properties {
                        Value::String(text) => serde_json::from_str(text)?,
                        other => serde_json::from_value(other.clone())?,
                    },
                };
                // Unknown ones are counted elsewhere.
                let Some(sent) = self.events.get(&number) else {
                    continue;
                };
                let browser = stored
                    .properties
                    .get("$lib")
                    .is_some_and(|lib| lib == "web");
                let json = event_json(&self.sender, browser, number, sent.uuid);
                let found =
                    differences(&serde_json::from_str(&json)?, &stored, sent.uuid, may_move);
                wrong.extend(
                    found
                        .into_iter()
                        .map(|what| format!("event {number}: {what}")),
                );
                compared += 1;
            }
        }
        Ok((wrong, compared))
    }

    /// Each distinct id is a person of its own, and has the last plan of one of its events.
    async fn compare_persons(&self) -> Result<Vec<String>> {
        let run = &self.options.run;
        let mut wrong = Vec::new();
        let rows = self
            .query(&format!(
                "SELECT uniqExact(distinct_id), uniqExact(person_id), \
                 uniqExact(concat(distinct_id, ' ', toString(person_id))) \
                 FROM events WHERE properties.lt_run = '{run}'"
            ))
            .await?;
        let Some(row) = rows.first() else {
            wrong.push("the count of the persons has no row".into());
            return Ok(wrong);
        };
        if row.iter().any(|count| *count != row[0]) {
            wrong.push(format!(
                "ids, persons and both together are {row:?}, not all equal"
            ));
        }
        let rows = self
            .query(&format!(
                "SELECT distinct_id, countIf(properties.new_plan = person.properties.plan) AS same \
                 FROM events WHERE properties.lt_run = '{run}' \
                 AND event = 'subscription changed' GROUP BY distinct_id HAVING same = 0 LIMIT 1000"
            ))
            .await?;
        wrong.extend(
            rows.iter()
                .map(|row| format!("person {}: a plan nobody set", row[0])),
        );
        Ok(wrong)
    }

    async fn compare_pairs(&self) -> Result<Vec<String>> {
        // Copies on another day, which only a clock that jumped excuses.
        let copies = if self.options.clock_ms > 0 {
            "(uniqExact(concat(toString(uuid), toString(toDate(timestamp)))) - uniqExact(uuid))"
        } else {
            "0"
        };
        let rows = self
            .query(&format!(
                "SELECT toInt(properties.lt_pair) AS pair, count() - {copies}, uniqExact(uuid), \
                 uniqExact(person_id), countIf(person.properties.from_old = '1') - {copies}, \
                 countIf(person.properties.from_new = '1') - {copies} \
                 FROM events WHERE properties.lt_pairs = '{}' GROUP BY pair LIMIT 50000",
                self.options.run
            ))
            .await?;
        let found: HashMap<u64, &[Value]> = rows
            .iter()
            .filter_map(|row| Some((row.first()?.as_u64()?, &row[1..])))
            .collect();
        let wanted = [5, 5, 1, 5, 5];
        let mut wrong = Vec::new();
        for (pair, acknowledged) in &self.pairs {
            let got = found.get(pair).copied().unwrap_or_default();
            // One that was not finished can be in any state.
            if *acknowledged && !got.iter().eq(wanted.iter()) {
                wrong.push(format!(
                    "pair {pair}: rows, events, persons, with old, with new are {got:?}, not {wanted:?}"
                ));
            }
        }
        Ok(wrong)
    }

    /// The page in every upload.
    async fn compare_recordings(&self) -> Result<Vec<String>> {
        let nodes: Value =
            serde_json::from_str(&format!("[{}]", snapshot_text(self.options.seed)))?;
        let mut wrong = Vec::new();
        for (recording, uploads) in &self.replays {
            let Some(body) = self.recording(*recording).await? else {
                continue;
            };
            let (mut marks, mut pages, mut metas) = (0, 0, 0);
            for line in body.lines() {
                let (_, event): (String, Value) = serde_json::from_str(line)?;
                match event["type"].as_u64() {
                    Some(2) if event["data"]["node"]["childNodes"] == nodes => pages += 1,
                    Some(4) if event["data"]["width"] == 2560 => metas += 1,
                    Some(5) => marks += 1,
                    _ => wrong.push(format!("recording {recording}: an event was changed")),
                }
                let known = |sent: &Sent| {
                    let at = event["timestamp"].as_i64().unwrap_or_default();
                    let moved = at.abs_diff(time_of(sent.uuid).timestamp_millis());
                    // The time is corrected by how far the two clocks are apart.
                    let may_move = match self.options.clock_ms {
                        0 => 0,
                        moved => REQUEST_MS + moved,
                    };
                    moved <= may_move.unsigned_abs()
                };
                if !uploads.iter().any(known) {
                    wrong.push(format!("recording {recording}: a time was changed"));
                }
            }
            if marks != pages || marks != metas {
                wrong.push(format!(
                    "recording {recording}: {marks} marks, {pages} pages, {metas} sizes"
                ));
            }
        }
        Ok(wrong)
    }

    /// None: there is no such recording.
    async fn recording(&self, number: u64) -> Result<Option<String>> {
        let options = &self.options;
        let session = app_tests::session_id(options.seed, number);
        let url = format!(
            "{}/api/projects/{}/session_recordings/{session}/snapshots",
            options.url, options.team
        );
        let response = self
            .http
            .get(url)
            .bearer_auth(&options.api_key)
            .send()
            .await?;
        let status = response.status().as_u16();
        let body = response.text().await?;
        ensure!(matches!(status, 200 | 404), "recordings answered {status}");
        Ok((status == 200).then_some(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judges_every_case() {
        let mut findings = Findings::default();
        for (number, acknowledged, count) in [
            (1, true, 1),
            (2, true, 0),
            (3, true, 2),
            (4, false, 0),
            (5, false, 1),
            (6, false, 2),
        ] {
            findings.judge(number, acknowledged, count);
        }
        assert_eq!(findings.missing, [2].into());
        assert_eq!(findings.doubled, [(3, 2), (6, 2)].into());
        assert_eq!((findings.visible, findings.open_but_stored), (1, 1));
    }

    #[test]
    fn every_change_of_an_event_is_found() {
        let sender = Sender {
            run: "r".into(),
            token: "phc_t".into(),
            seed: 1,
        };
        let uuid = app_tests::event_uuid(1, 7, 1_700_000_000_000);
        let sent: Value = serde_json::from_str(&event_json(&sender, true, 7, uuid)).unwrap();
        let mut properties = sent["properties"].as_object().unwrap().clone();
        let chain = properties.remove("$elements_chain");
        properties.remove("$process_person_profile");
        properties.insert("$ip".into(), "127.0.0.1".into());
        let stored = || Stored {
            event: sent["event"].as_str().unwrap().into(),
            distinct_id: sent["properties"]["distinct_id"].as_str().unwrap().into(),
            at_ms: 1_700_000_000_000,
            chain: chain
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            properties: properties.clone(),
        };
        assert_eq!(
            differences(&sent, &stored(), uuid, REQUEST_MS),
            Vec::<String>::new()
        );
        let changes: [fn(&mut Stored); 6] = [
            |stored| stored.event.push('x'),
            |stored| stored.distinct_id.clear(),
            |stored| stored.chain.push('x'),
            |stored| stored.at_ms += 60_000,
            |stored| drop(stored.properties.remove("utm_source")),
            |stored| drop(stored.properties.insert("more".into(), 1.into())),
        ];
        for change in changes {
            let mut stored = stored();
            change(&mut stored);
            assert_eq!(differences(&sent, &stored, uuid, REQUEST_MS).len(), 1);
        }
    }

    #[test]
    fn finds_marks() {
        let mut seen = HashMap::new();
        let event = json!({"type": 5, "data": {"tag": "lt_upload", "payload": {"uuid": "a"}}});
        mark(&event, &mut seen);
        mark(&json!({"type": 5, "data": {"tag": "other"}}), &mut seen);
        assert_eq!(seen, [("a".to_owned(), 1)].into());
    }
}
