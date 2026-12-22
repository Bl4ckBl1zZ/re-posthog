//! Sends events like SDKs do, at a set rate, and records what was acknowledged.
//!
//! The rate does not depend on how fast the server answers. Every event has a
//! number, a uuid made from seed and number, and both as properties, so that the
//! checker can find each one again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use app_tests::ledger::{Entry, Kind, State, Writer};
use app_tests::{Rng, event_uuid, expected_flag};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, Utc};
use clap::Parser;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Parser, Clone)]
struct Options {
    /// For example `http://10.211.223.4:8000`.
    #[arg(long)]
    url: String,
    #[arg(long)]
    token: String,
    /// Marks the events of this run.
    #[arg(long)]
    run: String,
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// JSON list of `{"seconds": 60, "from": 10, "to": 500}`, in events per second.
    #[arg(long)]
    schedule: String,
    #[arg(long)]
    ledger: PathBuf,
    #[arg(long)]
    report: PathBuf,
    /// Share of events that come from browsers through `/e/`. The rest is `/i/v1/`.
    #[arg(long, default_value_t = 0.7)]
    browser: f64,
    #[arg(long, default_value_t = 0.05)]
    flags_per_event: f64,
    #[arg(long, default_value_t = 0.01)]
    replay_per_event: f64,
    /// Share of acknowledged requests sent again, as if the answer had been lost.
    #[arg(long, default_value_t = 0.005)]
    resend: f64,
    #[arg(long, default_value_t = 2000)]
    users: u64,
    /// Flags are asked for these users in turn, so that each one is checked.
    #[arg(long, default_value_t = 400)]
    flag_users: u64,
    #[arg(long, default_value_t = 12)]
    attempts: u32,
    /// Longest wait before an event is sent again, also for `Retry-After`.
    #[arg(long, default_value_t = 5000)]
    max_delay_ms: u64,
    /// Time after the schedule for open requests and retries.
    #[arg(long, default_value_t = 30)]
    grace: u64,
    /// More open requests than this, and events are left out and counted.
    #[arg(long, default_value_t = 4000)]
    max_open: usize,
}

#[derive(Deserialize)]
struct Segment {
    seconds: f64,
    from: f64,
    to: f64,
}

struct Shared {
    options: Options,
    http: reqwest::Client,
    results: mpsc::UnboundedSender<Outcome>,
    open: AtomicUsize,
    start: Instant,
    deadline: Instant,
}

#[derive(Clone)]
struct Item {
    number: u64,
    uuid: Uuid,
    json: String,
}

enum Outcome {
    Settled(Entry),
    /// One HTTP answer. `status` 0 means there was none.
    Answer {
        path: &'static str,
        status: u16,
        micros: u64,
        at: Duration,
        /// Counts for the timeline.
        events: u32,
    },
    /// The server broke a rule that all SDKs depend on.
    Violation(String),
    Flags {
        checked: u32,
    },
}

/// Counts per second since the start.
#[derive(Default, Clone, Copy)]
struct Second {
    acknowledged: u32,
    refused: u32,
    unanswered: u32,
}

#[derive(Serialize)]
struct Latency {
    count: u64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    max_ms: f64,
}

/// Buckets that grow by 9 %.
#[derive(Default)]
struct Histogram {
    buckets: BTreeMap<u32, u64>,
    count: u64,
    max: u64,
}

impl Histogram {
    fn add(&mut self, micros: u64) {
        let bucket = ((micros.max(1) as f64).log2() * 8.0) as u32;
        *self.buckets.entry(bucket).or_default() += 1;
        self.count += 1;
        self.max = self.max.max(micros);
    }

    fn quantile(&self, share: f64) -> f64 {
        let wanted = (self.count as f64 * share).ceil() as u64;
        let mut seen = 0;
        for (bucket, count) in &self.buckets {
            seen += count;
            if seen >= wanted {
                let upper = 2f64.powf(f64::from(bucket + 1) / 8.0);
                return upper.min(self.max as f64) / 1000.0;
            }
        }
        0.0
    }

    fn summary(&self) -> Latency {
        Latency {
            count: self.count,
            p50_ms: self.quantile(0.5),
            p95_ms: self.quantile(0.95),
            p99_ms: self.quantile(0.99),
            max_ms: self.max as f64 / 1000.0,
        }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    let options = Options::parse();
    let schedule: Vec<Segment> = serde_json::from_str(&options.schedule).context("--schedule")?;
    ensure!(!schedule.is_empty(), "the schedule is empty");
    let total: f64 = schedule.iter().map(|segment| segment.seconds).sum();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .pool_max_idle_per_host(512)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let (results, inbox) = mpsc::unbounded_channel();
    let start = Instant::now();
    let shared = Arc::new(Shared {
        deadline: start + Duration::from_secs_f64(total + options.grace as f64),
        options: options.clone(),
        http,
        results,
        open: AtomicUsize::new(0),
        start,
    });
    let ledger = Writer::create(&options.ledger)?;
    let recorder = tokio::spawn(record(inbox, ledger));
    let offered = send(&shared, &schedule).await;
    // The recorder ends when the last request has dropped its sender.
    drop(shared);
    let mut report = recorder.await??;
    let wall = start.elapsed().as_secs_f64();
    let usage = usage()?;
    report["offered_events"] = offered.events.into();
    report["left_out_events"] = offered.left_out.into();
    report["offered_replays"] = offered.replays.into();
    report["run"] = options.run.into();
    report["seed"] = options.seed.into();
    report["seconds"] = wall.into();
    report["generator"] = json!({
        "cpu_seconds": usage.cpu,
        "cpu_percent_of_one_core": usage.cpu / wall * 100.0,
        "cpu_ms_per_1000_events": usage.cpu * 1e6 / offered.events.max(1) as f64,
        "peak_memory_mb": usage.peak_mb,
    });
    std::fs::write(&options.report, serde_json::to_vec_pretty(&report)?)?;
    writeln!(
        std::io::stdout(),
        "loadgen: {} events offered, {} acknowledged, {} open, {} rule violations, {:.1} % of one core, {:.0} MB",
        offered.events,
        report["acknowledged_events"],
        report["open_events"],
        report["violation_count"],
        usage.cpu / wall * 100.0,
        usage.peak_mb,
    )?;
    Ok(())
}

#[derive(Default)]
struct Offered {
    events: u64,
    left_out: u64,
    replays: u64,
}

/// Events due by `at` seconds into the schedule.
fn due(schedule: &[Segment], mut at: f64) -> f64 {
    let mut sum = 0.0;
    for segment in schedule {
        let part = at.clamp(0.0, segment.seconds);
        let slope = (segment.to - segment.from) / segment.seconds;
        sum += segment.from * part + slope * part * part / 2.0;
        at -= segment.seconds;
    }
    sum
}

async fn send(shared: &Arc<Shared>, schedule: &[Segment]) -> Offered {
    let options = &shared.options;
    let total: f64 = schedule.iter().map(|segment| segment.seconds).sum();
    let mut rng = Rng::new(options.seed);
    let mut offered = Offered::default();
    let mut next = 0u64;
    let (mut flags, mut flag_user, mut replays) = (0.0, 0u64, 0.0);
    let mut recording = (0u64, 0u64);
    let snapshot = snapshot_text(&mut rng);
    let mut tick = tokio::time::interval(Duration::from_millis(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
    // Size and kind of the next request, fixed before it is due.
    let mut plan = plan_request(&mut rng, options);
    loop {
        tick.tick().await;
        let at = shared.start.elapsed().as_secs_f64();
        let wanted = due(schedule, at.min(total)) as u64;
        while next + plan.1 <= wanted || (at >= total && next < wanted) {
            let (browser, size) = plan;
            let size = size.min(wanted - next);
            plan = plan_request(&mut rng, options);
            let numbers = next..next + size;
            next += size;
            if shared.open.load(Relaxed) >= options.max_open {
                offered.left_out += size;
                continue;
            }
            offered.events += size;
            let now = Utc::now();
            let items = numbers.map(|number| {
                let uuid = event_uuid(options.seed, number, now.timestamp_millis() as u64);
                let json = event_json(options, &mut rng, browser, number, uuid, now);
                Item { number, uuid, json }
            });
            let items: Vec<_> = items.collect();
            let resend = rng.unit() < options.resend;
            spawn(shared, |shared| async move {
                if browser {
                    browser_batch(&shared, items, resend).await;
                } else {
                    server_batch(&shared, items, resend).await;
                }
            });
            flags += size as f64 * options.flags_per_event;
            while flags >= 1.0 {
                flags -= 1.0;
                let user = format!("lt-user-{}", flag_user % options.flag_users);
                flag_user += 1;
                spawn(
                    shared,
                    |shared| async move { ask_flags(&shared, user).await },
                );
            }
            replays += size as f64 * options.replay_per_event;
            while replays >= 1.0 {
                replays -= 1.0;
                offered.replays += 1;
                // Twenty uploads belong to one recording.
                recording.1 += 1;
                if recording.1 == 20 {
                    recording = (recording.0 + 1, 0);
                }
                let uuid = event_uuid(
                    options.seed ^ 0x5e55,
                    offered.replays,
                    now.timestamp_millis() as u64,
                );
                let session = recording.0;
                let body = replay_json(options, session, uuid, now, &snapshot);
                spawn(shared, move |shared| async move {
                    replay_upload(&shared, session, uuid, body).await;
                });
            }
        }
        if at >= total {
            return offered;
        }
    }
}

fn plan_request(rng: &mut Rng, options: &Options) -> (bool, u64) {
    // Browsers send few events per request, server SDKs up to 100. The share is
    // by events, so requests of browsers are drawn more often.
    let (browser_size, server_size) = (4.5, 31.0);
    let browser = options.browser / browser_size;
    let server = (1.0 - options.browser) / server_size;
    if rng.unit() * (browser + server) < browser {
        (true, rng.between(1, 8))
    } else if rng.unit() < 0.2 {
        (false, 100)
    } else {
        (false, rng.between(1, 26))
    }
}

fn spawn<F>(shared: &Arc<Shared>, work: impl FnOnce(Arc<Shared>) -> F)
where
    F: Future<Output = ()> + Send + 'static,
{
    shared.open.fetch_add(1, Relaxed);
    let shared = shared.clone();
    let work = work(shared.clone());
    tokio::spawn(async move {
        work.await;
        shared.open.fetch_sub(1, Relaxed);
    });
}

fn iso(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// Bodies are written by hand: this is the generator's main cost.
fn event_json(
    options: &Options,
    rng: &mut Rng,
    browser: bool,
    number: u64,
    uuid: Uuid,
    now: DateTime<Utc>,
) -> String {
    let mark = format!(
        r#""lt_run":"{}","lt_seq":{number},"lt_uuid":"{uuid}""#,
        options.run
    );
    let user = rng.below(options.users);
    let timestamp = iso(now);
    if !browser {
        let (event, more) = match rng.below(20) {
            0 => (
                "subscription changed",
                format!(r#""$set":{{"plan":"plan-{}"}},"#, rng.below(4)),
            ),
            1..=9 => ("api request", String::new()),
            _ => ("order completed", String::new()),
        };
        return format!(
            r#"{{"event":"{event}","uuid":"{uuid}","distinct_id":"lt-user-{user}","timestamp":"{timestamp}","options":{{"process_person_profile":true}},"properties":{{{more}{mark},"amount":{},"currency":"EUR","path":"/v1/orders/{}","duration_ms":{},"region":"eu-{}","$lib":"posthog-node","$lib_version":"6.13.3","$is_server":true,"$geoip_disable":true}}}}"#,
            rng.below(100_000) as f64 / 100.0,
            rng.below(1_000_000),
            rng.below(900),
            rng.below(3),
        );
    }
    let page = rng.below(200);
    let (event, more) = match rng.below(20) {
        0..=7 => ("$pageview", r#""title":"Synthetic page","#.to_owned()),
        8..=14 => (
            "$autocapture",
            format!(
                r#""$event_type":"click","$ce_version":1,"$elements_chain":"span.label:text=\"Open\"nth-child=\"1\"nth-of-type=\"1\";button.btn.btn-primary:attr__class=\"btn btn-primary\"attr__data-id=\"{page}\"nth-child=\"3\"nth-of-type=\"2\";div.toolbar:nth-child=\"1\"nth-of-type=\"1\";main:nth-child=\"2\"nth-of-type=\"1\";body:nth-child=\"2\"nth-of-type=\"1\"","#
            ),
        ),
        15..=17 => (
            "$pageleave",
            format!(
                r#""$prev_pageview_pathname":"/p/{page}","$prev_pageview_duration":{},"$prev_pageview_max_scroll_percentage":0.8,"#,
                rng.below(300)
            ),
        ),
        _ => (
            "item added",
            format!(r#""sku":"sku-{page}","quantity":{},"#, rng.between(1, 5)),
        ),
    };
    // Most visitors are anonymous, as with `identified_only`.
    let known = rng.below(5) == 0;
    let distinct_id = if known {
        format!("lt-user-{user}")
    } else {
        format!("0197c5a0-{:04x}-7000-8000-{user:012x}", user & 0xffff)
    };
    format!(
        r#"{{"uuid":"{uuid}","event":"{event}","properties":{{{more}{mark},"token":"{token}","distinct_id":"{distinct_id}","$process_person_profile":{known},"$is_identified":{known},"$device_id":"0197c5a0-{user:04x}-7000-8000-00000000d0d0","$session_id":"0197c5a0-{user:04x}-7000-8000-0000000055e5","$window_id":"0197c5a0-{user:04x}-7000-8000-000000003333","$os":"Windows","$os_version":"10.0","$browser":"Chrome","$browser_version":143,"$browser_language":"en-GB","$browser_language_prefix":"en","$device_type":"Desktop","$raw_user_agent":"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36","$current_url":"https://app.example.test/p/{page}?tab=overview","$host":"app.example.test","$pathname":"/p/{page}","$screen_height":1440,"$screen_width":2560,"$viewport_height":1271,"$viewport_width":2560,"$referrer":"https://www.example.test/","$referring_domain":"www.example.test","utm_source":null,"utm_medium":null,"utm_campaign":null,"gclid":null,"$lib":"web","$lib_version":"1.467.5","$insert_id":"{number:016x}","$time":{seconds}.{millis:03},"$active_feature_flags":["lt-half"],"$feature/lt-half":true,"$configured_session_timeout_ms":1800000,"$sdk_debug_retry_queue_size":0,"$lib_custom_api_host":"https://events.example.test"}},"timestamp":"{timestamp}"}}"#,
        token = options.token,
        seconds = now.timestamp(),
        millis = now.timestamp_subsec_millis(),
    )
}

/// About 40 KB that compresses like a page.
fn snapshot_text(rng: &mut Rng) -> String {
    let mut nodes = String::new();
    for id in 2..500 {
        let words = [rng.below(5000), rng.below(5000)];
        nodes.push_str(&format!(
            r#"{{"type":2,"tagName":"div","attributes":{{"class":"row-{}"}},"childNodes":[{{"type":3,"textContent":"text {} {}","id":{}}}],"id":{id}}},"#,
            rng.below(40), words[0], words[1], id + 1000
        ));
    }
    nodes.pop();
    nodes
}

fn replay_json(
    options: &Options,
    session: u64,
    uuid: Uuid,
    now: DateTime<Utc>,
    nodes: &str,
) -> String {
    let ms = now.timestamp_millis();
    format!(
        r#"[{{"event":"$snapshot","uuid":"{uuid}","timestamp":"{at}","sent_at":"{at}","properties":{{"token":"{token}","distinct_id":"lt-user-{session}","$session_id":"{id}","$window_id":"{id}","$lib":"web","$snapshot_bytes":{size},"$snapshot_data":[{{"type":4,"timestamp":{ms},"data":{{"href":"https://app.example.test/","width":2560,"height":1271}}}},{{"type":5,"timestamp":{ms},"data":{{"tag":"lt_upload","payload":{{"uuid":"{uuid}"}}}}}},{{"type":2,"timestamp":{ms},"data":{{"node":{{"type":0,"childNodes":[{nodes}],"id":1}},"initialOffset":{{"left":0,"top":0}}}}}}]}}}}]"#,
        at = iso(now),
        token = options.token,
        id = app_tests::session_id(options.seed, session),
        size = nodes.len(),
    )
}

fn gzip(text: &str) -> Bytes {
    use flate2::{Compression, write::GzEncoder};
    let mut encoder = GzEncoder::new(Vec::with_capacity(text.len() / 3), Compression::fast());
    // Writing into memory cannot fail.
    let _ = encoder.write_all(text.as_bytes());
    encoder.finish().unwrap_or_default().into()
}

struct Reply {
    status: u16,
    body: Bytes,
    retry_after: Option<u64>,
}

impl Shared {
    fn report(&self, outcome: Outcome) {
        // Fails only when the recorder has ended after an error, which main reports.
        let _ = self.results.send(outcome);
    }

    fn settle(&self, kind: Kind, state: State, http: u16, number: u64, uuid: Uuid) {
        let at_ms = self.start.elapsed().as_millis() as u32;
        self.report(Outcome::Settled(Entry {
            kind,
            state,
            http,
            at_ms,
            number,
            uuid,
        }));
    }

    async fn call(
        &self,
        path: &'static str,
        events: u32,
        request: reqwest::RequestBuilder,
    ) -> Reply {
        let begin = Instant::now();
        let answer = async {
            let response = request.send().await?;
            let status = response.status().as_u16();
            let retry_after = response.headers().get("retry-after");
            let retry_after = retry_after.and_then(|value| value.to_str().ok()?.parse().ok());
            let body = response.bytes().await?;
            Ok::<_, reqwest::Error>(Reply {
                status,
                body,
                retry_after,
            })
        };
        let none = Reply {
            status: 0,
            body: Bytes::new(),
            retry_after: None,
        };
        let reply = answer.await.unwrap_or(none);
        self.report(Outcome::Answer {
            path,
            status: reply.status,
            micros: begin.elapsed().as_micros() as u64,
            at: self.start.elapsed(),
            events,
        });
        // docs/architecture.md, disk log rule 3.
        match reply.status {
            0 | 200 => {}
            503 if reply.retry_after.is_some() => {}
            503 => self.report(Outcome::Violation(format!(
                "{path}: 503 without Retry-After"
            ))),
            429 => self.report(Outcome::Violation(format!(
                "{path}: 429, on which browsers drop their events"
            ))),
            other => self.report(Outcome::Violation(format!("{path}: status {other}"))),
        }
        reply
    }

    /// Waits before the next attempt. False: give up.
    async fn back_off(&self, attempt: u32, reply: &Reply) -> bool {
        if attempt >= self.options.attempts {
            return false;
        }
        let asked = reply.retry_after.unwrap_or(0).saturating_mul(1000);
        let doubled = 200u64 << attempt.min(8);
        let delay = doubled.max(asked).min(self.options.max_delay_ms);
        let wake = Instant::now() + Duration::from_millis(delay);
        if wake >= self.deadline {
            return false;
        }
        tokio::time::sleep_until(wake).await;
        true
    }
}

/// posthog-js: gzip without any hint in the headers, success is status 200 only,
/// 4xx is final.
async fn v0(
    shared: &Shared,
    path: &'static str,
    body: Bytes,
    events: u32,
    resend: bool,
) -> (bool, u16) {
    let mut attempt = 0;
    loop {
        let send = |attempt: u32| {
            let now = Utc::now().timestamp_millis();
            let url = format!(
                "{}{path}?compression=gzip-js&ver=1.467.5&_={now}&retry_count={attempt}",
                shared.options.url
            );
            let request = shared.http.post(url).header("content-type", "text/plain");
            shared.call(path, events, request.body(body.clone()))
        };
        let reply = send(attempt).await;
        if reply.status == 200 {
            let parsed = serde_json::from_slice::<Value>(&reply.body).unwrap_or_default();
            if parsed["status"] != "Ok" {
                shared.report(Outcome::Violation(format!("{path}: 200 without status Ok")));
            }
            if resend {
                send(attempt + 1).await;
            }
            return (true, 200);
        }
        attempt += 1;
        if (400..500).contains(&reply.status) || !shared.back_off(attempt, &reply).await {
            return (false, reply.status);
        }
    }
}

async fn browser_batch(shared: &Shared, items: Vec<Item>, resend: bool) {
    let list: Vec<_> = items.iter().map(|item| item.json.as_str()).collect();
    let body = gzip(&format!("[{}]", list.join(",")));
    let work = v0(shared, "/e/", body, items.len() as u32, resend);
    let done = tokio::time::timeout_at(shared.deadline, work).await;
    let (stored, http) = done.unwrap_or((false, 0));
    let state = if stored {
        State::Acknowledged
    } else {
        State::Open
    };
    for item in items {
        shared.settle(Kind::Event, state, http, item.number, item.uuid);
    }
}

async fn replay_upload(shared: &Shared, session: u64, uuid: Uuid, body: String) {
    let work = v0(shared, "/s/", gzip(&body), 0, false);
    let done = tokio::time::timeout_at(shared.deadline, work).await;
    let (stored, http) = done.unwrap_or((false, 0));
    let state = if stored {
        State::Acknowledged
    } else {
        State::Open
    };
    shared.settle(Kind::Replay, state, http, session, uuid);
}

/// Current server SDKs: one result per event, and only events with `retry` are
/// sent again.
async fn server_batch(shared: &Shared, items: Vec<Item>, resend: bool) {
    let mut open: HashMap<Uuid, Item> = items.into_iter().map(|item| (item.uuid, item)).collect();
    let id = Uuid::new_v4();
    let mut attempt = 1u32;
    let work = async {
        while !open.is_empty() {
            let mut list: Vec<_> = open
                .values()
                .map(|item| (item.number, item.json.as_str()))
                .collect();
            list.sort_unstable();
            let list: Vec<_> = list.into_iter().map(|(_, json)| json).collect();
            let events = list.len() as u32;
            let body = gzip(&format!(
                r#"{{"created_at":"{}","historical_migration":false,"batch":[{}]}}"#,
                iso(Utc::now()),
                list.join(",")
            ));
            let send = |attempt: u32| {
                let request = shared
                    .http
                    .post(format!("{}/i/v1/analytics/events", shared.options.url))
                    .bearer_auth(&shared.options.token)
                    .header("content-type", "application/json")
                    .header("content-encoding", "gzip")
                    .header("user-agent", "posthog-node/6.13.3")
                    .header("posthog-sdk-info", "posthog-node/6.13.3")
                    .header("posthog-attempt", attempt.to_string())
                    .header("posthog-request-id", id.to_string())
                    .header("posthog-request-timestamp", iso(Utc::now()));
                shared.call("/i/v1/analytics/events", events, request.body(body.clone()))
            };
            let reply = send(attempt).await;
            let mut last = reply.status;
            if reply.status == 200 {
                let parsed = serde_json::from_slice::<Value>(&reply.body).unwrap_or_default();
                let mut finished = HashSet::new();
                for uuid in open.keys() {
                    let result = parsed["results"][uuid.to_string()]["result"].as_str();
                    match result {
                        Some("ok" | "warning") => {
                            finished.insert(*uuid);
                        }
                        Some("retry") => last = 503,
                        other => shared.report(Outcome::Violation(format!(
                            "/i/v1/analytics/events: result {other:?} for a valid event"
                        ))),
                    }
                }
                if resend {
                    send(attempt + 1).await;
                }
                for uuid in finished {
                    if let Some(item) = open.remove(&uuid) {
                        shared.settle(Kind::Event, State::Acknowledged, 200, item.number, uuid);
                    }
                }
                if open.is_empty() {
                    return 200;
                }
            }
            let last_chance = matches!(last, 200 | 400 | 401 | 402 | 413 | 415);
            if last_chance || !shared.back_off(attempt, &reply).await {
                return last;
            }
            attempt += 1;
        }
        200
    };
    let http = tokio::time::timeout_at(shared.deadline, work)
        .await
        .unwrap_or(0);
    for (uuid, item) in open {
        shared.settle(Kind::Event, State::Open, http, item.number, uuid);
    }
}

/// Every answer is compared with what the documented hash gives.
async fn ask_flags(shared: &Shared, user: String) {
    let body = json!({"token": shared.options.token, "distinct_id": user}).to_string();
    let request = shared
        .http
        .post(format!("{}/flags/?v=2", shared.options.url))
        .header("content-type", "application/json")
        .body(body);
    let reply = shared.call("/flags/", 0, request).await;
    if reply.status != 200 {
        return;
    }
    let parsed = serde_json::from_slice::<Value>(&reply.body).unwrap_or_default();
    if parsed["errorsWhileComputingFlags"] == true {
        // The SDK keeps its old value, so this is allowed while Postgres is away.
        return;
    }
    for key in ["lt-half", "lt-variant"] {
        let flag = &parsed["flags"][key];
        let got = match &flag["variant"] {
            Value::String(variant) if flag["enabled"] == true => variant.as_str().into(),
            _ => flag["enabled"].clone(),
        };
        let wanted = expected_flag(key, &user);
        if got != wanted {
            shared.report(Outcome::Violation(format!(
                "/flags/: {key} for {user} is {got}, expected {wanted}"
            )));
        }
    }
    shared.report(Outcome::Flags { checked: 2 });
}

async fn record(mut inbox: mpsc::UnboundedReceiver<Outcome>, mut ledger: Writer) -> Result<Value> {
    let mut counts = [[0u64; 2]; 2];
    let mut statuses: BTreeMap<&str, BTreeMap<u16, u64>> = BTreeMap::new();
    let mut latency: BTreeMap<&str, Histogram> = BTreeMap::new();
    let mut seconds: Vec<Second> = Vec::new();
    let mut violations: BTreeMap<String, u64> = BTreeMap::new();
    let mut flags = 0u64;
    let mut flushed = Instant::now();
    while let Some(outcome) = inbox.recv().await {
        match outcome {
            Outcome::Settled(entry) => {
                counts[entry.kind as usize][entry.state as usize - 1] += 1;
                ledger.add(&entry)?;
            }
            Outcome::Answer {
                path,
                status,
                micros,
                at,
                events,
            } => {
                *statuses.entry(path).or_default().entry(status).or_default() += 1;
                if status == 200 {
                    latency.entry(path).or_default().add(micros);
                }
                let index = at.as_secs() as usize;
                if seconds.len() <= index {
                    seconds.resize(index + 1, Second::default());
                }
                let second = &mut seconds[index];
                match status {
                    200 => second.acknowledged += events,
                    0 => second.unanswered += events,
                    _ => second.refused += events,
                }
            }
            Outcome::Violation(text) => {
                // One line per user would be too much if every flag is wrong.
                if violations.len() < 200 || violations.contains_key(&text) {
                    *violations.entry(text).or_default() += 1;
                } else {
                    *violations.entry("(more kinds)".into()).or_default() += 1;
                }
            }
            Outcome::Flags { checked } => flags += u64::from(checked),
        }
        if flushed.elapsed() > Duration::from_secs(1) {
            ledger.flush()?;
            flushed = Instant::now();
        }
    }
    ledger.flush()?;
    let latency: BTreeMap<_, _> = latency
        .iter()
        .map(|(path, all)| (path, all.summary()))
        .collect();
    let timeline: Vec<_> = seconds
        .iter()
        .map(|second| [second.acknowledged, second.refused, second.unanswered])
        .collect();
    Ok(json!({
        "acknowledged_events": counts[0][0],
        "open_events": counts[0][1],
        "acknowledged_replays": counts[1][0],
        "open_replays": counts[1][1],
        "flags_checked": flags,
        "statuses": statuses,
        "latency_of_200": latency,
        "violation_count": violations.values().sum::<u64>(),
        "violations": violations,
        "timeline_columns": ["acknowledged", "refused", "unanswered"],
        "timeline": timeline,
    }))
}

struct Usage {
    cpu: f64,
    peak_mb: f64,
}

fn usage() -> Result<Usage> {
    let stat = std::fs::read_to_string("/proc/self/stat")?;
    let after_name = stat.rsplit_once(')').context("stat")?.1;
    let fields: Vec<_> = after_name.split_whitespace().collect();
    // User and system time in ticks of 10 ms.
    let ticks: f64 = fields[11].parse::<f64>()? + fields[12].parse::<f64>()?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let peak = peak
        .and_then(|line| line.split_whitespace().next())
        .context("VmHWM")?;
    Ok(Usage {
        cpu: ticks / 100.0,
        peak_mb: peak.parse::<f64>()? / 1024.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Options {
        Options::parse_from([
            "loadgen",
            "--url",
            "http://x",
            "--token",
            "phc_t",
            "--run",
            "r",
            "--schedule",
            "[]",
            "--ledger",
            "l",
            "--report",
            "r",
        ])
    }

    #[test]
    fn schedule_adds_up() {
        let schedule: Vec<Segment> = serde_json::from_str(
            r#"[{"seconds":10,"from":0,"to":100},{"seconds":5,"from":20,"to":20}]"#,
        )
        .unwrap();
        assert_eq!(due(&schedule, 10.0), 500.0);
        assert_eq!(due(&schedule, 5.0), 125.0);
        assert_eq!(due(&schedule, 99.0), 600.0);
    }

    #[test]
    fn bodies_are_json_with_the_mark() {
        let mut rng = Rng::new(3);
        let options = options();
        for number in 0..500 {
            let uuid = event_uuid(1, number, 1_700_000_000_000);
            let text = event_json(
                &options,
                &mut rng,
                number % 2 == 0,
                number,
                uuid,
                Utc::now(),
            );
            let event: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(event["properties"]["lt_seq"], number);
            assert_eq!(event["properties"]["lt_uuid"], uuid.to_string());
        }
        let nodes = snapshot_text(&mut rng);
        let replay = replay_json(&options, 1, Uuid::nil(), Utc::now(), &nodes);
        assert!(
            serde_json::from_str::<Value>(&replay).unwrap()[0]["properties"]["$snapshot_data"]
                .is_array()
        );
    }

    #[test]
    fn the_mix_is_by_events() {
        let (mut rng, options) = (Rng::new(9), options());
        let mut sums = [0u64; 2];
        for _ in 0..200_000 {
            let (browser, size) = plan_request(&mut rng, &options);
            sums[usize::from(browser)] += size;
        }
        let share = sums[1] as f64 / (sums[0] + sums[1]) as f64;
        assert!((share - options.browser).abs() < 0.02, "{share}");
    }

    #[test]
    fn quantiles_are_close() {
        let mut all = Histogram::default();
        for micros in 1..=100_000 {
            all.add(micros);
        }
        assert!((all.quantile(0.5) - 50.0).abs() < 5.0);
        assert!((all.quantile(0.99) - 99.0).abs() < 9.0);
    }
}
