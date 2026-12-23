//! Forwards a copy of everything to the old PostHog.
//!
//! It reads the log with a position of its own, so the old instance can be slow or away
//! without holding up ingestion. The rules for what is sent are in
//! `docs/compat/migration/07-mirror-and-cutover.md`.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use app_core::context::Context;
use app_core::event::{CapturedEvent, CapturedReplay, LogRecord};
use app_core::log::{Consumer as Name, Entry, LogError, Offset, RECORD_OVERHEAD, Start, Stream};
use chrono::{DateTime, SecondsFormat, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use futures::{StreamExt, TryStreamExt};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_ENCODING, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use serde_json::json;
use serde_json::value::RawValue;
use tokio::time::Instant;
use uuid::Uuid;

use crate::consumer::newer;
use crate::json::{Object, clean, is_truthy, quoted};
use crate::metrics::{COUNTERS, MirrorCounters};
use crate::retry::{Backoff, until_done};
use crate::rules::iso;
use crate::warnings::{self, Warnings};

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
    /// The limits of the log for events and for recordings, if each has its own.
    /// Otherwise they share `log_max_bytes`.
    pub log_limits: Option<(u64, u64)>,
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
            log_limits: None,
        }
    }
}

/// Requests at the same time, each for other tokens or sessions.
const CONNECTIONS: usize = 4;
/// Recordings per read. All of them can be sent again after a crash.
const RECORDINGS: usize = 8;
/// Failures in a row after which the content of a request can be the cause, first and
/// for the parts of a request for which that was so.
const SUSPECTED: u32 = 5;
const SUSPECTED_AGAIN: u32 = 2;
/// How often another request has to work in between before one record is given up. An
/// old instance that just comes back would pass once.
const CONFIRMED: u32 = 3;
/// Larger recordings are not used to test whether the old instance works.
const MAX_TEST: usize = 256 << 10;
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
                stop(&context, stream, options.retry).await
            })
            .await;
        }
        return std::future::pending().await;
    };
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(options.timeout)
        // Shorter than what servers use, so that they do not close it just when a
        // request is sent.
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
        last_taken: Mutex::default(),
        counters: match stream {
            Stream::Replay => &COUNTERS.replay,
            _ => &COUNTERS.events,
        },
    };
    tokio::join!(mirror(Stream::Events).run(), mirror(Stream::Replay).run());
}

async fn stop(context: &Context, stream: Stream, retry: Duration) -> Result<(), LogError> {
    let position = match context.log.position(stream, Name::Mirror).await {
        Err(LogError::NotRegistered) => return Ok(()),
        other => other?,
    };
    let unsent = position.committed..context.log.bounds(stream).await?.end;
    if !unsent.is_empty() {
        tracing::warn!(stream = stream.name(), ?unsent, "the mirror was turned off");
        give_up(context, stream, unsent, retry).await?;
    }
    context.log.unregister(stream, Name::Mirror).await
}

/// Stores that these records are not in the old instance, where the comparison of both
/// looks for it. The caller moves the position after that, so a crash in between can
/// only list records that arrive after all.
async fn give_up(
    context: &Context,
    stream: Stream,
    range: Range<Offset>,
    retry: Duration,
) -> Result<(), LogError> {
    let received = async |offset| {
        let batch = context.log.read(stream, offset, Some(range.end), 1).await?;
        Ok::<_, LogError>(batch.entries.first().and_then(|entry| {
            let Entry::Record(record) = entry else {
                return None;
            };
            match stream {
                Stream::Replay => {
                    CapturedReplay::decode(&record.payload).map(|replay| replay.received_at)
                }
                _ => CapturedEvent::decode(&record.payload).map(|event| event.received_at),
            }
            .ok()
        }))
    };
    let range_json = json!({
        "stream": stream.name(),
        "first": range.start,
        "end": range.end,
        "from": received(range.start).await?,
        "to": received(range.end - 1).await?,
    });
    let count = range.end - range.start;
    until_done("warnings", retry, async |_| {
        warnings::add_range(&context.postgres, "mirror_given_up", &range_json, count).await
    })
    .await;
    Ok(())
}

struct Mirror {
    context: Context,
    options: MirrorOptions,
    url: String,
    marker: String,
    http: reqwest::Client,
    stream: Stream,
    counters: &'static MirrorCounters,
    /// A request with one record that was taken. Sent again, it shows whether the old
    /// instance works.
    last_taken: Mutex<Option<String>>,
}

/// What the old instance said to a request.
#[derive(Debug, PartialEq)]
enum Answer {
    Accepted,
    /// It will never take this. 0: we could not make a request of it.
    Refused(u16),
    /// The address leads to a server that takes nothing from a mirror.
    Loop,
    /// It is too much now, whatever the content is.
    Busy(Option<Duration>),
    /// It took nothing. Trying again can help. 0: there was no connection.
    Later(u16, Option<Duration>),
    /// Nobody knows whether it took it.
    Unknown,
}

/// Why the mirror cannot go on until somebody changes something.
struct Stopped(String);

/// Records that have to arrive in order.
struct Queue {
    token: String,
    items: Vec<Item>,
}

struct Item {
    uuid: Uuid,
    received_at: DateTime<Utc>,
    json: String,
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
                let Stopped(reason) = self.forward().await;
                COUNTERS.stopped(self.part(), reason);
                tokio::time::sleep(self.options.retry).await;
            };
            let needs_room = async {
                loop {
                    check.tick().await;
                    if self.is_in_the_way().await {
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

    fn part(&self) -> &'static str {
        match self.stream {
            Stream::Replay => "mirror_replay",
            _ => "mirror_events",
        }
    }

    /// Sends what is in the log for ever, each record at least once: a batch is sent
    /// again after a crash, or if its answer got lost.
    ///
    /// For events that changes nothing, because they have the same uuid. A recording is
    /// stored twice there: its size and its counts of clicks and keys are too high, and
    /// it takes the space twice until it expires. The player leaves out snapshots that
    /// are identical, so it looks the same. A recording that is missing would have a gap.
    async fn forward(&self) -> Stopped {
        let retry = self.options.retry;
        let log = &self.context.log;
        let is_replay = self.stream == Stream::Replay;
        let mut sent_before = HashSet::new();
        let mut refusals_in_a_row = 0;
        loop {
            let position = async |_| log.position(self.stream, Name::Mirror).await;
            let start = until_done("mirror", retry, position).await.committed;
            until_done("mirror", retry, async |_| {
                log.wait_for(self.stream, start).await
            })
            .await;
            if !is_replay {
                tokio::time::sleep(self.options.gather).await;
            }
            let started = Instant::now();
            let limit = self.options.batch_bytes;
            let read = async |_| log.read(self.stream, start, None, limit).await;
            let mut batch = until_done("mirror", retry, read).await;
            if is_replay && let Some(Entry::Record(next)) = batch.entries.get(RECORDINGS) {
                batch.next = next.offset;
                batch.entries.truncate(RECORDINGS);
            }
            if let Some((index, offset, version)) = newer(&batch.entries) {
                if index == 0 {
                    return Stopped(format!(
                        "the log has a record of a newer version of this server: offset \
                         {offset}, format {version}. Start the newer version again"
                    ));
                }
                batch.next = offset;
                batch.entries.truncate(index);
            }

            let mut queues = self.queues(&batch.entries);
            if is_replay {
                // The client sent some of them twice.
                for (key, queue) in &mut queues {
                    let session = &key.1;
                    queue
                        .items
                        .retain(|item| sent_before.insert((item.uuid, session.clone())));
                }
                if sent_before.len() > 10_000 {
                    sent_before.clear();
                }
            } else {
                self.leave_out_sent_back(&mut queues).await;
            }
            let count: usize = queues.values().map(|queue| queue.items.len()).sum();
            let sends = queues
                .into_values()
                .map(|queue| self.send(queue, batch.next));
            let sends = futures::stream::iter(sends).buffer_unordered(CONNECTIONS);
            let results: Result<Vec<_>, Stopped> = sends.try_collect().await;
            let refused: Vec<Refusal> = match results {
                Ok(refused) => refused.into_iter().flatten().collect(),
                Err(stopped) => return stopped,
            };

            refusals_in_a_row = if refused.len() < count {
                0
            } else {
                refusals_in_a_row + refused.len() as u32
            };
            self.report(&refused, start..batch.next).await;
            let commit = async |_| log.commit(self.stream, Name::Mirror, batch.next).await;
            until_done("mirror", retry, commit).await;
            COUNTERS.goes_on(self.part());
            let sent = count - refused.len();
            self.counters.sent.fetch_add(sent as u64, Relaxed);
            self.counters
                .refused
                .fetch_add(refused.len() as u64, Relaxed);
            self.slow_down(refusals_in_a_row).await;
            let pause = if is_replay {
                let sizes = batch.entries.iter().map(|entry| match entry {
                    Entry::Record(record) => record.payload.len() + RECORD_OVERHEAD,
                    Entry::Lost { .. } => 0,
                });
                let rate = f64::from(self.options.replay_bytes_per_second.max(1));
                sizes.sum::<usize>() as f64 / rate
            } else {
                count as f64 / f64::from(self.options.events_per_second.max(1))
            };
            tokio::time::sleep_until(started + Duration::from_secs_f64(pause)).await;
        }
    }

    /// Those that `migrate rollback --send-events` has sent already.
    async fn leave_out_sent_back(&self, queues: &mut HashMap<(String, String), Queue>) {
        let uuids = queues.values().flat_map(|queue| &queue.items);
        let uuids: Vec<Uuid> = uuids.map(|item| item.uuid).collect();
        let sent = sqlx::query_scalar("SELECT uuid FROM migration_sent_back WHERE uuid = ANY($1)");
        let sent: Result<Vec<Uuid>, _> = sent.bind(uuids).fetch_all(&self.context.postgres).await;
        // Sent twice is better than not at all: the old instance keeps one of them.
        let sent: HashSet<Uuid> = sent.unwrap_or_default().into_iter().collect();
        if !sent.is_empty() {
            for queue in queues.values_mut() {
                queue.items.retain(|item| !sent.contains(&item.uuid));
            }
            queues.retain(|_, queue| !queue.items.is_empty());
        }
    }

    /// By token, which keeps the events of each person in order, and for recordings by
    /// token and session.
    fn queues(&self, entries: &[Entry]) -> HashMap<(String, String), Queue> {
        let mut queues: HashMap<(String, String), Queue> = HashMap::new();
        for entry in entries {
            let Entry::Record(record) = entry else {
                continue;
            };
            // Lost and unreadable events are reported by ingestion.
            let (token, session, item) = if self.stream == Stream::Replay {
                let Ok(replay) = CapturedReplay::decode(&record.payload) else {
                    tracing::error!(offset = record.offset, "unreadable recording not forwarded");
                    continue;
                };
                let item = Item {
                    uuid: replay.uuid,
                    received_at: replay.received_at,
                    json: replay_json(&replay),
                };
                (replay.token, replay.session_id, item)
            } else {
                let Ok(event) = CapturedEvent::decode(&record.payload) else {
                    continue;
                };
                let Some(json) = event_json(&event, &self.marker) else {
                    let offset = record.offset;
                    tracing::warn!(
                        offset,
                        "MIRROR_URL leads back to this server: event not forwarded"
                    );
                    continue;
                };
                let item = Item {
                    uuid: event.uuid,
                    received_at: event.received_at,
                    json,
                };
                (event.token, String::new(), item)
            };
            let queue = queues.entry((token.clone(), session));
            let queue = queue.or_insert_with(|| Queue {
                token,
                items: vec![],
            });
            queue.items.push(item);
        }
        queues
    }

    /// The body for these. Recordings are sent one by one.
    fn body(&self, token: &str, items: &[Item]) -> String {
        let mut list = items.iter().map(|item| item.json.as_str());
        if self.stream == Stream::Replay {
            return list.next().unwrap_or_default().into();
        }
        let list = list.collect::<Vec<_>>().join(",");
        format!("{{\"api_key\":{},\"batch\":[{list}]}}", quoted(token))
    }

    /// Sends a queue in order. Returns those that are refused. `after` is where the
    /// batch ends.
    async fn send(&self, queue: Queue, after: Offset) -> Result<Vec<Refusal>, Stopped> {
        let count = queue.items.len();
        let mut refused = vec![];
        let refuse = |item: &Item, status| Refusal {
            uuid: item.uuid,
            status,
            at: item.received_at,
        };
        // Parts still to send, the next one last.
        let mut parts: Vec<(usize, usize)> = match self.stream {
            Stream::Replay => (0..count).rev().map(|n| (n, n + 1)).collect(),
            _ => Vec::from([(0, count)]),
        };
        let mut suspected = SUSPECTED;
        while let Some((from, to)) = parts.pop() {
            if from == to {
                continue;
            }
            let part = from..to;
            let Some(status) = self.deliver(&queue, part, after, &mut suspected).await? else {
                continue;
            };
            if status == 401 {
                // About the token, so it goes for all that is left.
                refused.extend(queue.items[from..].iter().map(|item| refuse(item, status)));
                break;
            }
            // One bad event makes it refuse the whole request.
            if to - from > 1 {
                let middle = from.midpoint(to);
                parts.push((middle, to));
                parts.push((from, middle));
            } else {
                refused.push(refuse(&queue.items[from], status));
            }
        }
        Ok(refused)
    }

    /// Sends a part of the queue until there is an answer. Returns the status if it is
    /// refused, or if it keeps failing while other requests work: then its content is
    /// the cause, or something in between does not like it.
    async fn deliver(
        &self,
        queue: &Queue,
        part: Range<usize>,
        after: Offset,
        suspected: &mut u32,
    ) -> Result<Option<u16>, Stopped> {
        let items = &queue.items[part.clone()];
        let body = self.body(&queue.token, items);
        let is_single = items.len() == 1;
        let mut backoff = Backoff::new(self.options.retry / 60, self.options.retry);
        let (mut failures, mut confirmed) = (0, 0);
        loop {
            let (status, wait) = match self.post(&body).await {
                Answer::Accepted => {
                    let one = self.body(&queue.token, &items[..1]);
                    if one.len() <= MAX_TEST {
                        *lock(&self.last_taken) = Some(one);
                    }
                    return Ok(None);
                }
                Answer::Refused(status) => return Ok(Some(status)),
                Answer::Loop => {
                    return Err(Stopped(format!(
                        "MIRROR_URL leads to this server or another one like it, which refuses \
                         requests with {HEADER}. Set the address of the old PostHog"
                    )));
                }
                Answer::Busy(wait) => {
                    self.wait(&mut backoff, wait).await;
                    continue;
                }
                Answer::Later(status, wait) => (status, wait),
                Answer::Unknown => (504, None),
            };
            failures += 1;
            // Giving up needs more than splitting, which loses nothing.
            if failures >= if is_single { SUSPECTED } else { *suspected } {
                match self.others_work(queue, &part, after).await {
                    Some(true) => {
                        confirmed += 1;
                        if !is_single || confirmed >= CONFIRMED {
                            *suspected = SUSPECTED_AGAIN;
                            return Ok(Some(status));
                        }
                        continue;
                    }
                    Some(false) => confirmed = 0,
                    // There is nothing to compare with, until it is split.
                    None if !is_single => return Ok(Some(status)),
                    None => {}
                }
            }
            self.wait(&mut backoff, wait).await;
        }
    }

    /// Whether the old instance takes another request now. `None`: there is none.
    async fn others_work(&self, queue: &Queue, part: &Range<usize>, after: Offset) -> Option<bool> {
        let last = lock(&self.last_taken).clone();
        let body = if let Some(last) = last {
            last
        } else {
            // One that is sent before its turn comes again in its turn. Any of them, as
            // it can be another bad one.
            let mut others: Vec<String> = vec![];
            for (n, item) in queue.items.iter().enumerate() {
                if !part.contains(&n) {
                    others.push(self.body(&queue.token, std::slice::from_ref(item)));
                }
            }
            if others.is_empty() {
                let limit = self.options.batch_bytes;
                let read = self.context.log.read(self.stream, after, None, limit);
                for queue in self.queues(&read.await.ok()?.entries).values() {
                    let bodies = queue.items.iter();
                    others.extend(
                        bodies.map(|item| self.body(&queue.token, std::slice::from_ref(item))),
                    );
                }
            }
            if others.is_empty() {
                return None;
            }
            others.swap_remove(rand::random_range(0..others.len()))
        };
        Some(self.post(&body).await == Answer::Accepted)
    }

    async fn post(&self, body: &str) -> Answer {
        let url = match self.stream {
            Stream::Replay => format!("{}/s/", self.url),
            _ => format!("{}/batch/", self.url),
        };
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        let body = encoder.write_all(body.as_bytes());
        let Ok(body) = body.and_then(|()| encoder.finish()) else {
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
            Ok(mut response) => {
                let header = response.headers().get(RETRY_AFTER);
                let seconds = header.and_then(|value| value.to_str().ok()?.trim().parse().ok());
                let status = response.status();
                if status == StatusCode::BAD_REQUEST && is_about_the_header(&mut response).await {
                    return Answer::Loop;
                }
                answer(status, seconds.map(Duration::from_secs))
            }
            Err(error) if error.is_connect() => {
                tracing::warn!(error = %error.without_url(), "no connection to the old PostHog");
                Answer::Later(0, None)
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
    /// new events, so the mirror gives way before that, recordings first.
    async fn is_in_the_way(&self) -> bool {
        let Some(own) = self.held(self.stream).await else {
            return false;
        };
        let is_replay = self.stream == Stream::Replay;
        let mut used = own.used;
        let mut limit = self.context.config.log_max_bytes;
        let mut replay_can_give = false;
        if let Some((events, replay)) = self.options.log_limits {
            limit = if is_replay { replay } else { events };
        } else {
            let other = if is_replay {
                Stream::Events
            } else {
                Stream::Replay
            };
            if let Some(other) = self.held(other).await {
                used += other.used;
                replay_can_give = !is_replay && other.by_mirror >= limit / 20;
            }
        }
        // If little is held by the mirror, something else fills the log.
        used >= limit / 10 * 8 && own.by_mirror >= limit / 20 && !replay_can_give
    }

    /// How much of the log a stream takes.
    async fn held(&self, stream: Stream) -> Option<Held> {
        let log = &self.context.log;
        let ingest = log.position(stream, Name::Ingest).await.ok()?.committed;
        let mirror = log.position(stream, Name::Mirror).await.ok()?.committed;
        let directory = self.context.config.data_dir.join("log").join(stream.name());
        let size = move || {
            let used = size_from(&directory, mirror.min(ingest));
            Held {
                used,
                by_mirror: used - size_from(&directory, ingest).min(used),
            }
        };
        tokio::task::spawn_blocking(size).await.ok()
    }

    async fn give_up_half(&self) -> Result<(), LogError> {
        let log = &self.context.log;
        let start = log.position(self.stream, Name::Mirror).await?.committed;
        let end = log.position(self.stream, Name::Ingest).await?.committed;
        if end <= start {
            return Ok(());
        }
        let next = start + (end - start).div_ceil(2);
        tracing::error!(
            stream = self.stream.name(),
            first = start,
            end = next,
            "the log is nearly full, so these records are not forwarded"
        );
        give_up(&self.context, self.stream, start..next, self.options.retry).await?;
        log.reset(self.stream, Name::Mirror, Start::At(next))
            .await?;
        self.counters.given_up.fetch_add(next - start, Relaxed);
        Ok(())
    }
}

/// Bytes of the log of one stream.
struct Held {
    /// Not yet read by both ingestion and the mirror.
    used: u64,
    /// The part of it that only the mirror still needs.
    by_mirror: u64,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the server says that it takes nothing from a mirror.
async fn is_about_the_header(response: &mut reqwest::Response) -> bool {
    let mut text = vec![];
    while text.len() < 4096
        && let Ok(Some(chunk)) = response.chunk().await
    {
        text.extend(chunk);
    }
    let text = String::from_utf8_lossy(&text).to_ascii_lowercase();
    text.contains(&HEADER.to_ascii_lowercase())
}

fn answer(status: StatusCode, retry_after: Option<Duration>) -> Answer {
    match status.as_u16() {
        200..=299 => Answer::Accepted,
        // About the content or the token. Other refusals, such as 404, come from
        // something in between or a wrong address, and say nothing about the record.
        status @ (400 | 401 | 413 | 422) => Answer::Refused(status),
        // The proxy waited for the server, which may have taken it.
        504 => Answer::Unknown,
        429 => Answer::Busy(retry_after),
        status => Answer::Later(status, retry_after),
    }
}

/// Size of the files of a stream that have records at this offset or later. A file has
/// the offset of its first record in its name, and those that both consumers have read
/// are deleted when room is needed.
pub fn size_from(directory: &Path, offset: Offset) -> u64 {
    let entries = std::fs::read_dir(directory).into_iter().flatten().flatten();
    let mut files: Vec<(Offset, u64)> = entries
        .filter_map(|entry| {
            let name = entry.file_name();
            let (first, _) = name.to_str()?.strip_suffix(".seg")?.split_once('-')?;
            Some((first.parse().ok()?, entry.metadata().ok()?.len()))
        })
        .collect();
    files.sort_unstable();
    let next = files.iter().skip(1).map(|(first, _)| *first);
    let ends = next.chain([Offset::MAX]);
    let needed = files.iter().zip(ends).filter(|(_, end)| *end > offset);
    needed.map(|((_, size), _)| size).sum()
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

/// An event out of the events table, for sending it to the old instance later.
pub struct StoredEvent {
    pub uuid: Uuid,
    pub event: String,
    pub distinct_id: String,
    pub timestamp: DateTime<Utc>,
    pub properties: String,
    pub elements_chain: String,
}

impl StoredEvent {
    /// As the mirror would have sent it. `None` if the old instance has sent it here.
    pub fn forwarded(self, marker: &str) -> Option<String> {
        let mut properties = self.properties;
        if !self.elements_chain.is_empty() {
            let json = clean(&properties);
            let mut with_elements = Object::parse(&json).unwrap_or_default();
            // PostHog takes it in this form too.
            with_elements.set_text("$elements_chain", &self.elements_chain);
            properties = with_elements.to_json();
        }
        let event = CapturedEvent {
            token: String::new(),
            uuid: self.uuid,
            event: self.event,
            distinct_id: self.distinct_id,
            timestamp: self.timestamp,
            received_at: self.timestamp,
            sent_at: None,
            ip: None,
            historical_migration: false,
            skip_person_processing: false,
            properties: RawValue::from_string(properties).ok()?,
        };
        event_json(&event, marker)
    }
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
    fn files_of_the_log_count_until_they_are_read() {
        let directory = tempfile::tempdir().unwrap();
        for (first, size) in [(0, 1), (10, 20), (30, 300)] {
            let name = format!("{first:020}-{:016x}.seg", 7);
            std::fs::write(directory.path().join(name), vec![0; size]).unwrap();
        }
        std::fs::write(directory.path().join("other"), "x").unwrap();
        for (offset, size) in [
            (0, 321),
            (9, 321),
            (10, 320),
            (29, 320),
            (30, 300),
            (99, 300),
        ] {
            assert_eq!(size_from(directory.path(), offset), size, "from {offset}");
        }
        assert_eq!(size_from(&directory.path().join("none"), 0), 0);
    }

    #[test]
    fn only_answers_about_the_record_are_final() {
        let of = |status| answer(StatusCode::from_u16(status).unwrap(), None);
        assert_eq!(of(200), Answer::Accepted);
        for status in [400, 401, 413, 422] {
            assert_eq!(of(status), Answer::Refused(status));
        }
        for status in [301, 403, 404, 408, 500, 502, 503] {
            assert_eq!(of(status), Answer::Later(status, None));
        }
        assert_eq!(of(429), Answer::Busy(None));
        assert_eq!(of(504), Answer::Unknown);
    }
}
