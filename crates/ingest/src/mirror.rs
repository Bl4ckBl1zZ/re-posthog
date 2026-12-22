//! Forwards a copy of everything to the old PostHog.
//!
//! It reads the log with a position of its own, so the old instance can be slow or away
//! without holding up ingestion. The rules for what is sent are in
//! `docs/compat/migration/07-mirror-and-cutover.md`.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedEvent, CapturedReplay, LogRecord};
use app_core::log::{Consumer as Name, Entry, LogError, Offset, RECORD_OVERHEAD, Start, Stream};
use chrono::{DateTime, SecondsFormat, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_ENCODING, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use serde_json::json;
use tokio::time::Instant;
use uuid::Uuid;

use crate::json::{Object, clean, is_truthy, quoted};
use crate::metrics::{COUNTERS, MirrorCounters};
use crate::retry::{Backoff, until_done};
use crate::rules::iso;
use crate::warnings::Warnings;

#[derive(Debug, Clone)]
pub struct MirrorOptions {
    /// Limit of one read. A request is not larger than this and one record.
    pub batch_bytes: usize,
    pub events_per_second: u32,
    pub replay_bytes_per_second: u32,
    /// Time for events to come together.
    pub gather: Duration,
    pub retry: Duration,
    pub timeout: Duration,
    /// How often to look if the log is getting full.
    pub check: Duration,
}

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            batch_bytes: 2 << 20,
            events_per_second: 1000,
            replay_bytes_per_second: 10 << 20,
            gather: Duration::from_secs(1),
            retry: Duration::from_secs(60),
            timeout: Duration::from_secs(30),
            check: Duration::from_secs(60),
        }
    }
}

/// Requests at the same time, each for other tokens or sessions.
const CONNECTIONS: usize = 4;
/// Recordings per read. All of them can be lost in a crash, see [`Mirror::recordings`].
const RECORDINGS: usize = 8;
/// Refusals in a row after which the fault is probably not in the records.
const SUSPICIOUS: u32 = 20;
/// Header of all requests, by which the receiver can see a loop.
const HEADER: &str = "X-Mirrored-By";

/// Runs for ever if a mirror is configured. Otherwise the log no longer keeps
/// anything for it.
pub async fn run(context: Context, options: MirrorOptions) {
    let Some(config) = context.config.mirror.clone() else {
        for stream in [Stream::Events, Stream::Replay] {
            until_done("mirror", options.retry, async |_| {
                stop(&context, stream).await
            })
            .await;
        }
        return std::future::pending().await;
    };
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(options.timeout)
        // Shorter than what servers use. A request on a connection that they close just
        // then has no answer, and a recording would not be sent again.
        .pool_idle_timeout(Duration::from_secs(10))
        // A redirect would turn the request into a GET. The address must be right.
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let http = match http {
        Ok(http) => http,
        Err(error) => {
            tracing::error!(%error, "the mirror cannot start");
            return std::future::pending().await;
        }
    };
    let mirror = |stream| Mirror {
        context: context.clone(),
        options: options.clone(),
        url: config.url.clone(),
        marker: config.marker.clone(),
        http: http.clone(),
        stream,
        counters: match stream {
            Stream::Replay => &COUNTERS.replay,
            _ => &COUNTERS.events,
        },
    };
    tokio::join!(mirror(Stream::Events).run(), mirror(Stream::Replay).run());
}

async fn stop(context: &Context, stream: Stream) -> Result<(), LogError> {
    let position = match context.log.position(stream, Name::Mirror).await {
        Err(LogError::NotRegistered) => return Ok(()),
        other => other?,
    };
    let end = context.log.bounds(stream).await?.end;
    if position.committed < end {
        let unsent = position.committed..end;
        tracing::warn!(stream = stream.name(), ?unsent, "the mirror was turned off");
    }
    context.log.unregister(stream, Name::Mirror).await
}

struct Mirror {
    context: Context,
    options: MirrorOptions,
    url: String,
    marker: String,
    http: reqwest::Client,
    stream: Stream,
    counters: &'static MirrorCounters,
}

/// What the old instance said to a request.
#[derive(Debug, PartialEq)]
enum Answer {
    Accepted,
    /// It will never take this. 0: we could not make a request of it.
    Refused(u16),
    /// It took nothing. Trying again can help.
    Later(Option<Duration>),
    /// Nobody knows whether it took it.
    Unknown,
}

/// A record that was not taken.
struct Refusal {
    uuid: Uuid,
    status: u16,
    at: DateTime<Utc>,
}

impl Mirror {
    async fn run(self) {
        until_done("mirror", self.options.retry, async |_| {
            // What waits in the log was sent to us only.
            self.context
                .log
                .register(self.stream, Name::Mirror, Start::Oldest)
                .await
        })
        .await;
        let mut check = tokio::time::interval(self.options.check);
        loop {
            // Checked from outside, because an old instance that is away holds up the
            // rest for as long as it takes.
            let forward = async {
                match self.stream {
                    Stream::Replay => self.recordings().await,
                    _ => self.events().await,
                }
            };
            let needs_room = async {
                loop {
                    check.tick().await;
                    if self.is_log_filling().await {
                        return;
                    }
                }
            };
            tokio::select! {
                () = forward => {}
                () = needs_room => {
                    until_done("mirror", self.options.retry, async |_| self.give_up_half().await)
                        .await;
                }
            }
        }
    }

    /// Sends events for ever. One that is sent twice after a crash does no harm,
    /// because it has the same uuid.
    async fn events(&self) {
        let retry = self.options.retry;
        let log = &self.context.log;
        let mut refusals_in_a_row = 0;
        loop {
            let position = async |_| log.position(self.stream, Name::Mirror).await;
            let start = until_done("mirror", retry, position).await.committed;
            until_done("mirror", retry, async |_| {
                log.wait_for(self.stream, start).await
            })
            .await;
            tokio::time::sleep(self.options.gather).await;
            let started = Instant::now();
            let limit = self.options.batch_bytes;
            let read = async |_| log.read(self.stream, start, None, limit).await;
            let batch = until_done("mirror", retry, read).await;

            // One queue per project keeps the events of each person in order.
            let mut by_token: HashMap<String, Vec<(CapturedEvent, String)>> = HashMap::new();
            let mut last = None;
            let mut count = 0;
            for entry in &batch.entries {
                // Lost and unreadable records are reported by ingestion.
                let Entry::Record(record) = entry else {
                    continue;
                };
                let Ok(event) = CapturedEvent::decode(&record.payload) else {
                    continue;
                };
                last = Some(event.received_at);
                count += 1;
                match event_json(&event, &self.marker) {
                    Some(json) => {
                        by_token
                            .entry(event.token.clone())
                            .or_default()
                            .push((event, json));
                    }
                    None => tracing::warn!(
                        offset = record.offset,
                        "MIRROR_URL leads back to this server: event not forwarded"
                    ),
                }
            }
            let sends = by_token
                .into_iter()
                .map(|(token, events)| self.send_events(token, events));
            let sends = futures::stream::iter(sends).buffer_unordered(CONNECTIONS);
            let results: Vec<_> = sends.collect().await;
            let refused: Vec<Refusal> = results.into_iter().flatten().collect();

            refusals_in_a_row = if refused.len() < count {
                0
            } else {
                refusals_in_a_row + refused.len() as u32
            };
            self.report(&refused, start..batch.next).await;
            let commit = async |_| log.commit(self.stream, Name::Mirror, batch.next).await;
            until_done("mirror", retry, commit).await;
            self.finished(last, count as u64, refused.len() as u64);
            self.slow_down(refusals_in_a_row).await;
            let rate = f64::from(self.options.events_per_second.max(1));
            let pause = Duration::from_secs_f64(count as f64 / rate);
            tokio::time::sleep_until(started + pause).await;
        }
    }

    /// Sends the events of one project in order. Returns those that are refused.
    async fn send_events(
        &self,
        token: String,
        events: Vec<(CapturedEvent, String)>,
    ) -> Vec<Refusal> {
        let mut refused = vec![];
        // Parts still to send, the next one last.
        let mut parts = Vec::from([(0, events.len())]);
        let url = format!("{}/batch/", self.url);
        while let Some((from, to)) = parts.pop() {
            let mut body = format!("{{\"api_key\":{},\"batch\":[", quoted(&token));
            for (n, (_, json)) in events[from..to].iter().enumerate() {
                if n > 0 {
                    body.push(',');
                }
                body.push_str(json);
            }
            body.push_str("]}");
            let mut backoff = Backoff::new(self.options.retry / 60, self.options.retry);
            let answer = loop {
                match self.post(&url, body.as_bytes()).await {
                    Answer::Later(wait) => self.wait(&mut backoff, wait).await,
                    // The uuids make sending again harmless.
                    Answer::Unknown => self.wait(&mut backoff, None).await,
                    answer => break answer,
                }
            };
            let Answer::Refused(status) = answer else {
                continue;
            };
            // One bad event makes it refuse the whole request.
            if to - from > 1 {
                let middle = from.midpoint(to);
                parts.push((middle, to));
                parts.push((from, middle));
            } else if let Some((event, _)) = events.get(from) {
                refused.push(Refusal {
                    uuid: event.uuid,
                    status,
                    at: event.received_at,
                });
            }
        }
        refused
    }

    /// Sends recordings for ever. The old side does not notice a repeat, and would
    /// play it twice. So whatever may have arrived is not sent again: `prepare` marks
    /// what is on its way, and is taken back only if it certainly did not arrive.
    async fn recordings(&self) {
        let retry = self.options.retry;
        let log = &self.context.log;
        let mut sent_before = HashSet::new();
        let mut refusals_in_a_row = 0;
        loop {
            let position = async |_| log.position(self.stream, Name::Mirror).await;
            let position = until_done("mirror", retry, position).await;
            let start = position.committed;
            if let Some(end) = position.prepared {
                tracing::warn!(records = ?(start..end), "recordings may be missing in the old PostHog");
                self.counters.given_up.fetch_add(end - start, Relaxed);
                let commit = async |_| log.commit(self.stream, Name::Mirror, end).await;
                until_done("mirror", retry, commit).await;
                continue;
            }
            until_done("mirror", retry, async |_| {
                log.wait_for(self.stream, start).await
            })
            .await;
            let started = Instant::now();
            let limit = self.options.batch_bytes;
            let read = async |_| log.read(self.stream, start, None, limit).await;
            let mut batch = until_done("mirror", retry, read).await;
            if let Some(Entry::Record(next)) = batch.entries.get(RECORDINGS) {
                batch.next = next.offset;
                batch.entries.truncate(RECORDINGS);
            }

            // One queue per session keeps its parts in order.
            let mut by_session: HashMap<String, Vec<CapturedReplay>> = HashMap::new();
            let mut last = None;
            let (mut count, mut bytes) = (0, 0);
            for entry in &batch.entries {
                let Entry::Record(record) = entry else {
                    continue;
                };
                bytes += record.payload.len() + RECORD_OVERHEAD;
                let Ok(replay) = CapturedReplay::decode(&record.payload) else {
                    tracing::error!(offset = record.offset, "unreadable recording not forwarded");
                    continue;
                };
                last = Some(replay.received_at);
                // The client sent it twice.
                if !sent_before.insert((replay.uuid, replay.session_id.clone())) {
                    continue;
                }
                count += 1;
                by_session
                    .entry(replay.session_id.clone())
                    .or_default()
                    .push(replay);
            }
            if sent_before.len() > 10_000 {
                sent_before.clear();
            }

            let prepare = async |_| log.prepare(self.stream, Name::Mirror, batch.next).await;
            until_done("mirror", retry, prepare).await;
            let mut waiting: Vec<_> = by_session.into_values().collect();
            let mut refused: Vec<Refusal> = vec![];
            let mut any_left = false;
            let mut backoff = Backoff::new(retry / 60, retry);
            loop {
                let sends = std::mem::take(&mut waiting).into_iter();
                let sends = sends.map(|parts| self.send_session(parts));
                let sends = futures::stream::iter(sends).buffer_unordered(CONNECTIONS);
                let mut wait = None;
                for result in sends.collect::<Vec<_>>().await {
                    refused.extend(result.refused);
                    any_left |= result.any_sent;
                    wait = wait.max(result.wait);
                    if !result.left.is_empty() {
                        waiting.push(result.left);
                    }
                }
                if waiting.is_empty() {
                    break;
                }
                // It can take hours. A restart then finds the batch as if new.
                if !any_left {
                    let back = Start::At(start);
                    let reset = async |_| log.reset(self.stream, Name::Mirror, back).await;
                    until_done("mirror", retry, reset).await;
                }
                self.wait(&mut backoff, wait).await;
                if !any_left {
                    until_done("mirror", retry, prepare).await;
                }
            }
            refusals_in_a_row = if refused.len() < count {
                0
            } else {
                refusals_in_a_row + refused.len() as u32
            };
            self.report(&refused, start..batch.next).await;
            let commit = async |_| log.commit(self.stream, Name::Mirror, batch.next).await;
            until_done("mirror", retry, commit).await;
            self.finished(last, count as u64, refused.len() as u64);
            self.slow_down(refusals_in_a_row).await;
            let rate = f64::from(self.options.replay_bytes_per_second.max(1));
            tokio::time::sleep_until(started + Duration::from_secs_f64(bytes as f64 / rate)).await;
        }
    }

    /// Stops at the first part that has to wait.
    async fn send_session(&self, parts: Vec<CapturedReplay>) -> SessionResult {
        let url = format!("{}/s/", self.url);
        let mut result = SessionResult::default();
        let mut parts = parts.into_iter();
        while let Some(replay) = parts.next() {
            match self.post(&url, replay_json(&replay).as_bytes()).await {
                Answer::Accepted => result.any_sent = true,
                Answer::Unknown => {
                    result.any_sent = true;
                    self.counters.given_up.fetch_add(1, Relaxed);
                    tracing::warn!("no answer to a recording, which is not sent again");
                }
                Answer::Refused(status) => result.refused.push(Refusal {
                    uuid: replay.uuid,
                    status,
                    at: replay.received_at,
                }),
                Answer::Later(wait) => {
                    result.wait = wait;
                    result.left = std::iter::once(replay).chain(parts).collect();
                    break;
                }
            }
        }
        result
    }

    async fn post(&self, url: &str, body: &[u8]) -> Answer {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        let Ok(body) = encoder.write_all(body).and_then(|()| encoder.finish()) else {
            return Answer::Refused(0);
        };
        // Not every marker can be a header.
        let marker = HeaderValue::from_str(&self.marker);
        let marker = marker.unwrap_or(HeaderValue::from_static("yes"));
        let request = self
            .http
            .post(url)
            .header(CONTENT_TYPE, "application/json")
            .header(CONTENT_ENCODING, "gzip")
            .header(HEADER, marker)
            .body(body);
        match request.send().await {
            Ok(response) => {
                let header = response.headers().get(RETRY_AFTER);
                let seconds = header.and_then(|value| value.to_str().ok()?.trim().parse().ok());
                answer(response.status(), seconds.map(Duration::from_secs))
            }
            Err(error) if error.is_connect() => {
                tracing::warn!(error = %error.without_url(), "no connection to the old PostHog");
                Answer::Later(None)
            }
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "no answer from the old PostHog");
                Answer::Unknown
            }
        }
    }

    async fn wait(&self, backoff: &mut Backoff, wanted: Option<Duration>) {
        COUNTERS.error("mirror");
        // Its wish counts, but not for hours.
        let wanted = wanted.unwrap_or_default().min(self.options.retry * 5);
        let delay = backoff.delay().max(wanted);
        tracing::warn!(
            stream = self.stream.name(),
            ?delay,
            "the old PostHog takes nothing now"
        );
        tokio::time::sleep(delay).await;
    }

    /// If everything is refused, the address or a proxy is probably wrong. Going on at
    /// full speed would then leave out everything in a short time.
    async fn slow_down(&self, refusals_in_a_row: u32) {
        if refusals_in_a_row >= SUSPICIOUS {
            tracing::error!(
                refusals_in_a_row,
                "the old PostHog refuses everything: check MIRROR_URL"
            );
            tokio::time::sleep(self.options.retry).await;
        }
    }

    fn finished(&self, last: Option<DateTime<Utc>>, records: u64, refused: u64) {
        self.counters.sent.fetch_add(records - refused, Relaxed);
        self.counters.refused.fetch_add(refused, Relaxed);
        if let Some(last) = last {
            self.counters
                .finished_at
                .store(last.timestamp_millis(), Relaxed);
        }
    }

    async fn report(&self, refused: &[Refusal], batch: std::ops::Range<Offset>) {
        let Some(first) = refused.first() else {
            return;
        };
        let mut warnings = Warnings::default();
        for Refusal { uuid, status, at } in refused {
            tracing::error!(%uuid, status, "the old PostHog refuses a record for good");
            warnings.add(
                None,
                "mirror_refused",
                *at,
                1,
                json!({ "uuid": uuid, "status": status }),
            );
        }
        let name = format!(
            "mirror:{}:{}-{}",
            self.stream.name(),
            batch.start,
            batch.end
        );
        let postgres = &self.context.postgres;
        tracing::warn!(
            status = first.status,
            count = refused.len(),
            "records are not in the mirror"
        );
        until_done("warnings", self.options.retry, async |_| {
            warnings.save(postgres, &name).await
        })
        .await;
    }

    /// The log keeps what is not sent yet. If it got full, capture would have to refuse
    /// new events, so the mirror gives way before that.
    async fn is_log_filling(&self) -> bool {
        let limit = self.context.config.log_max_bytes / 10 * 8;
        let directory = self.context.config.data_dir.join("log");
        let size = tokio::task::spawn_blocking(move || size_of(&directory)).await;
        if size.unwrap_or(0) < limit {
            return false;
        }
        let log = &self.context.log;
        let mirror = log.position(self.stream, Name::Mirror).await;
        let ingest = log.position(self.stream, Name::Ingest).await;
        // Otherwise it is not this mirror that keeps the log full.
        matches!((mirror, ingest), (Ok(mirror), Ok(ingest)) if mirror.committed < ingest.committed)
    }

    async fn give_up_half(&self) -> Result<(), LogError> {
        let log = &self.context.log;
        let position = log.position(self.stream, Name::Mirror).await?;
        let start = position.committed;
        let end = log.position(self.stream, Name::Ingest).await?.committed;
        if end <= start {
            return Ok(());
        }
        let half = start + (end - start).div_ceil(2);
        // Recordings that are on their way must not be sent again.
        let next = half.max(position.prepared.unwrap_or(half));
        log.reset(self.stream, Name::Mirror, Start::At(next))
            .await?;
        let count = next - start;
        tracing::error!(
            stream = self.stream.name(),
            first = start,
            end = next,
            "the log is nearly full, so these records are not forwarded"
        );
        self.counters.given_up.fetch_add(count, Relaxed);
        let mut warnings = Warnings::default();
        let sample = json!({ "stream": self.stream.name(), "first": start, "end": next });
        warnings.add(None, "mirror_given_up", Utc::now(), count, sample);
        let name = format!("mirror:{}:given-up:{start}-{next}", self.stream.name());
        if let Err(error) = warnings.save(&self.context.postgres, &name).await {
            tracing::warn!(%error, "cannot store a warning");
        }
        Ok(())
    }
}

#[derive(Default)]
struct SessionResult {
    /// Not sent, in order.
    left: Vec<CapturedReplay>,
    wait: Option<Duration>,
    any_sent: bool,
    refused: Vec<Refusal>,
}

fn answer(status: StatusCode, retry_after: Option<Duration>) -> Answer {
    match status.as_u16() {
        200..=299 => Answer::Accepted,
        // About the content or the token. Other refusals, such as 404, come from
        // something in between or a wrong address, and say nothing about the record.
        status @ (400 | 401 | 413 | 422) => Answer::Refused(status),
        // The proxy waited for the server, which may have taken it.
        504 => Answer::Unknown,
        _ => Answer::Later(retry_after),
    }
}

fn size_of(directory: &Path) -> u64 {
    let entries = std::fs::read_dir(directory).into_iter().flatten().flatten();
    let size = |entry: std::fs::DirEntry| match entry.metadata() {
        Ok(metadata) if metadata.is_dir() => size_of(&entry.path()),
        Ok(metadata) => metadata.len(),
        Err(_) => 0,
    };
    entries.map(size).sum()
}

/// The event as the old instance has to get it. `None` if we sent it ourselves.
fn event_json(event: &CapturedEvent, marker: &str) -> Option<String> {
    let json = clean(event.properties.get());
    let mut properties = Object::parse(&json).unwrap_or_default();
    if properties
        .text("$mirrored_by")
        .is_some_and(|by| by == marker)
    {
        return None;
    }
    // It would fill in the address of our server.
    if !is_truthy(properties.get("$ip")) {
        match event.ip {
            Some(ip) => properties.set_text("$ip", &ip.to_string()),
            None => {
                properties.set_text("$ip", "0.0.0.0");
                properties.set_raw("$geoip_disable", "true");
            }
        }
    }
    properties.set_text("$mirrored_by", marker);
    if let Some(sent_at) = event.sent_at {
        properties.set_text("$sent_at", &iso(sent_at));
    }
    // No `sent_at`: it would move the time by as long as the event waited here.
    let mut out = format!(
        "{{\"event\":{},\"uuid\":\"{}\",\"distinct_id\":{},\"timestamp\":\"{}\",\"properties\":",
        quoted(&event.event),
        event.uuid,
        quoted(&event.distinct_id),
        event.timestamp.to_rfc3339_opts(SecondsFormat::Micros, true),
    );
    properties.write(&mut out);
    out.push('}');
    Some(out)
}

/// The recording as its client would send it, with corrected times.
fn replay_json(replay: &CapturedReplay) -> String {
    let mut properties = Object::default();
    for (key, text) in [
        ("token", &replay.token),
        ("distinct_id", &replay.distinct_id),
        ("$session_id", &replay.session_id),
        ("$window_id", &replay.window_id),
        ("$snapshot_source", &replay.snapshot_source),
        ("$lib", &replay.library),
    ] {
        properties.set_text(key, text);
    }
    if let Some(host) = &replay.host {
        properties.set_text("$snapshot_host", host);
    }
    properties.set_raw("$snapshot_data", corrected_items(replay));
    let mut out = format!(
        "[{{\"event\":\"$snapshot\",\"uuid\":\"{}\",\"distinct_id\":{},\"timestamp\":\"{}\",\"properties\":",
        replay.uuid,
        quoted(&replay.distinct_id),
        iso(replay.received_at),
    );
    properties.write(&mut out);
    out.push_str("}]");
    out
}

/// PostHog compares `sent_at` with the arrival and corrects the times in steps of 5
/// minutes. Our delay would count as a wrong clock, so we do that here.
fn corrected_items(replay: &CapturedReplay) -> String {
    const STEP: i64 = 5 * 60 * 1000;
    let items = replay.items.get();
    let skew = replay
        .sent_at
        .map(|sent| (sent - replay.received_at).num_milliseconds());
    let skew = (skew.unwrap_or(0) + STEP / 2).div_euclid(STEP) * STEP;
    let parsed: Result<Vec<&serde_json::value::RawValue>, _> = serde_json::from_str(items);
    let Some(parsed) = parsed.ok().filter(|_| skew != 0) else {
        return items.into();
    };
    let corrected = parsed.into_iter().map(|item| {
        let Ok(mut object) = Object::parse(item.get()) else {
            return item.get().to_owned();
        };
        let time = object
            .get("timestamp")
            .and_then(|raw| raw.parse::<f64>().ok());
        match time.filter(|time| *time > 0.0) {
            Some(time) => {
                object.set_raw("timestamp", json!(time as i64 - skew).to_string());
                object.to_json()
            }
            None => item.get().to_owned(),
        }
    });
    format!("[{}]", corrected.collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use serde_json::value::RawValue;

    /// The cases that were worked out for the migration.
    #[test]
    fn events_are_forwarded_as_in_the_fixtures() {
        let file = include_str!("../../../fixtures/migration/mirror/forward.json");
        let fixtures: Value = serde_json::from_str(file).unwrap();
        let cases = fixtures["cases"].as_array().unwrap();
        assert!(cases.len() >= 9);
        for case in cases {
            let ours = &case["ours"];
            let text = |value: &Value| value.as_str().unwrap().to_owned();
            let ip = case["client_ip"].as_str().unwrap().parse().unwrap();
            let event = CapturedEvent {
                token: "t".into(),
                uuid: text(&ours["uuid"]).parse().unwrap(),
                event: text(&ours["event"]),
                distinct_id: text(&ours["distinct_id"]),
                timestamp: text(&ours["timestamp"]).parse().unwrap(),
                received_at: Utc::now(),
                sent_at: case["sent_at"].as_str().map(|time| time.parse().unwrap()),
                ip: (case["project"]["we_store_ip"] == true).then_some(ip),
                historical_migration: false,
                skip_person_processing: false,
                properties: RawValue::from_string(ours["properties"].to_string()).unwrap(),
            };
            let sent = event_json(&event, fixtures["marker"].as_str().unwrap()).unwrap();
            let sent: Value = serde_json::from_str(&sent).unwrap();
            assert_eq!(sent, case["forward"], "{}", case["name"]);
        }
    }

    fn replay(sent_at: Option<&str>, items: &str) -> CapturedReplay {
        CapturedReplay {
            token: "t".into(),
            uuid: Uuid::nil(),
            distinct_id: "d".into(),
            session_id: "s".into(),
            window_id: "w".into(),
            received_at: "2026-04-02T09:00:00Z".parse().unwrap(),
            sent_at: sent_at.map(|time| time.parse().unwrap()),
            snapshot_source: "web".into(),
            library: "web".into(),
            host: None,
            items: RawValue::from_string(items.into()).unwrap(),
        }
    }

    #[test]
    fn times_of_recordings_are_corrected_in_steps() {
        let items = r#"[{"type":3,"data":"\u0000\u001f\u008b","timestamp":1000000},{"type":4}]"#;
        for (sent_at, time) in [
            (None, 1_000_000),
            (Some("2026-04-02T09:02:29Z"), 1_000_000),
            (Some("2026-04-02T09:02:31Z"), 700_000),
            (Some("2026-04-02T08:54:00Z"), 1_300_000),
        ] {
            let body = replay_json(&replay(sent_at, items));
            let expected = items.replace("1000000", &time.to_string());
            assert!(body.contains(&expected), "{sent_at:?}: {body}");
            assert!(!body.contains("sent_at"));
            assert!(serde_json::from_str::<Value>(&body).is_ok());
        }
    }

    #[test]
    fn only_answers_about_the_record_are_final() {
        let of = |status| answer(StatusCode::from_u16(status).unwrap(), None);
        assert_eq!(of(200), Answer::Accepted);
        for status in [400, 401, 413] {
            assert_eq!(of(status), Answer::Refused(status));
        }
        for status in [301, 403, 404, 408, 429, 500, 502, 503] {
            assert_eq!(of(status), Answer::Later(None), "{status}");
        }
        assert_eq!(of(504), Answer::Unknown);
    }
}
