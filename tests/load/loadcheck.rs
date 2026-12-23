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
use app_tests::ledger::{self, Kind, State};
use clap::Parser;
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

/// Events per group of the first query.
const GROUP: u64 = 1000;
/// Groups read event by event in one query: at most 50,000 rows with duplicates.
const GROUPS_AT_ONCE: usize = 20;
/// Differences listed in the report, by kind.
const LISTED: usize = 50;

#[derive(Parser)]
struct Options {
    #[arg(long)]
    url: String,
    /// Id of the environment, for `/api/projects/<id>/query/`.
    #[arg(long)]
    team: u64,
    /// Personal API key.
    #[arg(long, env = "API_KEY")]
    api_key: String,
    #[arg(long)]
    run: String,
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
        }
    }
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()?;
    let checker = Checker {
        options,
        http,
        events,
        replays,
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
    let ok = found.clean() && recordings.clean();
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
        "events": checker.describe(&found),
        "replays": checker.describe(&recordings),
    });
    std::fs::write(&checker.options.report, serde_json::to_vec_pretty(&report)?)?;
    writeln!(
        std::io::stdout(),
        "loadcheck: {} of {acknowledged} acknowledged events, missing {}, doubled {}, foreign {}; recordings: missing {}, doubled {}, foreign {}; visible after {settled:.1} s",
        found.visible,
        found.missing.len(),
        found.doubled.len(),
        found.foreign.len(),
        recordings.missing.len(),
        recordings.doubled.len(),
        recordings.foreign.len(),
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
                "{}/api/projects/{}/query/",
                options.url, options.team
            ))
            .bearer_auth(&options.api_key)
            .json(&json!({
                "query": {"kind": "HogQLQuery", "query": sql},
                "freshness": "recalculate",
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
        let rows = self
            .query(&format!(
                "SELECT toInt(properties.lt_seq) AS number, toString(uuid) AS id, count() AS rows \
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
        let options = &self.options;
        for (recording, uploads) in &self.replays {
            let session = app_tests::session_id(options.seed, *recording);
            let url = format!(
                "{}/api/projects/{}/session_recordings/{session}/snapshots/",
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
            let mut seen: HashMap<String, u64> = HashMap::new();
            if status == 200 {
                marks(&serde_json::from_str(&body)?, &mut seen);
            }
            for sent in uploads {
                let count = seen.remove(&sent.uuid.to_string()).unwrap_or(0);
                findings.judge(*recording, sent.acknowledged, count);
            }
            findings.foreign.extend(seen.into_keys());
        }
        Ok(findings)
    }

    fn describe(&self, findings: &Findings) -> Value {
        let id = |number: &u64| {
            let uuid = self.events.get(number).map(|sent| sent.uuid);
            json!({"number": number, "uuid": uuid})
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

/// Finds `{"tag": "lt_upload", "payload": {"uuid": ...}}` at any depth, so the
/// shape around the rrweb events does not matter. Newline-separated text inside a
/// string is not searched.
fn marks(value: &Value, seen: &mut HashMap<String, u64>) {
    match value {
        Value::Array(all) => all.iter().for_each(|one| marks(one, seen)),
        Value::Object(all) if all.get("tag").is_some_and(|tag| tag == "lt_upload") => {
            if let Some(uuid) = value["payload"]["uuid"].as_str() {
                *seen.entry(uuid.into()).or_default() += 1;
            }
        }
        Value::Object(all) => all.values().for_each(|one| marks(one, seen)),
        _ => {}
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
    fn finds_marks_at_any_depth() {
        let mut seen = HashMap::new();
        let mark = json!({"type": 5, "data": {"tag": "lt_upload", "payload": {"uuid": "a"}}});
        marks(&json!({"snapshots": [{"w": [mark, mark]}]}), &mut seen);
        assert_eq!(seen, [("a".to_owned(), 2)].into());
    }
}
