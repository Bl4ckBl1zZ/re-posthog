//! Sends a copy of each upload to the old PostHog, while a project moves.
//!
//! PostHog gives every record a new id when it arrives and removes no doubles. So each one
//! gets two attributes on its way: [`MIRRORED_BY`] on its resource, by which `migrate copy`
//! leaves it out, and [`MIRRORED_ID`] with its id here, by which `migrate verify` finds it.
//! For the same reason an upload is sent again only if it was surely not taken. If the
//! answer is not clear, it may be missing there.
//!
//! The old instance may be slow or away: intake and storage here do not wait for it.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::ops::Range;
use std::time::Duration;

use app_core::context::Context;
use app_core::log::{Consumer, Entry, LogError, Offset, Record, Start, Stream};
use chrono::{DateTime, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use futures::StreamExt as _;
use prost::Message as _;
use reqwest::header::{CONTENT_ENCODING, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use serde_json::json;
use tokio::time::sleep;

use crate::otlp::{self, Any, AnyValue, KeyValue, LogsRequest, Resource, TracesRequest};
use crate::record::{Head, Signal};
use crate::repeats::{self, Reader};
use crate::rows::row_id;

pub const MIRRORED_BY: &str = "$mirrored_by";
pub const MIRRORED_ID: &str = "$mirrored_uuid";

const STREAM: Stream = Stream::Logs;
const CONSUMER: Consumer = Consumer::Mirror;
/// Uploads per read, sent at the same time. All of them can be sent again after a crash.
const AT_ONCE: usize = 4;
/// How often an upload is sent that makes the old instance fail.
const FAILURES: u32 = 20;

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub read_bytes: usize,
    /// Longest pause between attempts.
    pub retry: Duration,
    pub timeout: Duration,
    /// How often to look if the log is getting full.
    pub check: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            read_bytes: 8 << 20,
            retry: Duration::from_secs(60),
            timeout: Duration::from_secs(60),
            check: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Answer {
    Accepted,
    /// It will never take this.
    Refused(u16),
    /// It failed, and says so.
    Failed(u16),
    /// It is away or has too much to do, whatever the content is.
    Later(Option<Duration>),
    /// Nobody knows whether it took it.
    Unknown,
}

struct Mirror<'a> {
    context: &'a Context,
    settings: Settings,
    url: &'a str,
    marker: &'a str,
    http: reqwest::Client,
}

/// Runs for ever if a mirror is configured. Otherwise the log no longer keeps anything
/// for it.
pub async fn run(context: &Context, settings: Settings) {
    let Some(config) = &context.config.mirror else {
        while let Err(error) = stop(context).await {
            tracing::error!(%error, "cannot turn off the mirror of logs, trying again");
            sleep(settings.retry).await;
        }
        return std::future::pending().await;
    };
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(settings.timeout)
        // Shorter than what servers use, so that they do not close it just when a
        // request is sent.
        .pool_idle_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let http = match http {
        Ok(http) => http,
        Err(error) => {
            tracing::error!(%error, "the mirror of logs cannot start");
            return std::future::pending().await;
        }
    };
    let mirror = Mirror {
        context,
        settings,
        url: &config.url,
        marker: &config.marker,
        http,
    };
    loop {
        // Checked from outside, because an old instance that is away holds up the rest.
        let result = tokio::select! {
            result = mirror.forward() => result,
            () = mirror.until_in_the_way() => mirror.give_up_half().await,
        };
        if let Err(error) = result {
            tracing::error!(%error, "the mirror of logs failed, trying again");
            sleep(settings.retry).await;
        }
    }
}

async fn stop(context: &Context) -> anyhow::Result<()> {
    let position = match context.log.position(STREAM, CONSUMER).await {
        Err(LogError::NotRegistered) => return Ok(()),
        other => other?,
    };
    let unsent = position.committed..context.log.bounds(STREAM).await?.end;
    if !unsent.is_empty() {
        tracing::warn!(
            ?unsent,
            "the mirror was turned off before it had sent all logs"
        );
        note(context, unsent, "turned off").await?;
    }
    Ok(context.log.unregister(STREAM, CONSUMER).await?)
}

/// Keeps that these uploads may not be in the old instance, for the list of warnings.
async fn note(context: &Context, range: Range<Offset>, reason: &str) -> anyhow::Result<()> {
    let received = async |offset| {
        let batch = context.log.read(STREAM, offset, Some(range.end), 1).await?;
        let Some(Entry::Record(record)) = batch.entries.first() else {
            return Ok::<_, LogError>(None);
        };
        Ok(Head::decode(&record.payload)
            .ok()
            .map(|(head, _)| head.received_at))
    };
    let to = received(range.end - 1).await?;
    let count = range.end - range.start;
    let postgres = &context.postgres;
    // The list must not get an entry for each upload if the old instance refuses many. Then
    // others between them can have been accepted.
    let longer = sqlx::query(
        "UPDATE ingestion_warnings SET count = count + $3, last_seen_at = now(), \
         sample = jsonb_set(jsonb_set(sample, '{ranges,-1,end}', to_jsonb($2::bigint)), \
         '{ranges,-1,to}', coalesce(to_jsonb($5::timestamptz), 'null')) \
         WHERE team_id IS NULL AND type = 'mirror_given_up' \
         AND day = (now() AT TIME ZONE 'UTC')::date \
         AND sample->'ranges'->-1->>'stream' = 'logs' \
         AND sample->'ranges'->-1->>'reason' = $4 \
         AND ((sample->'ranges'->-1->>'end')::bigint = $1 \
         OR (sample->'ranges'->-1->>'end')::bigint < $1 AND $4 LIKE 'refused%')",
    )
    .bind(i64::try_from(range.start)?)
    .bind(i64::try_from(range.end)?)
    .bind(i64::try_from(count)?)
    .bind(reason)
    .bind(to)
    .execute(postgres)
    .await?;
    if longer.rows_affected() > 0 {
        return Ok(());
    }
    let range_json = json!({
        "stream": STREAM.name(),
        "first": range.start,
        "end": range.end,
        "from": received(range.start).await?,
        "to": to,
        "reason": reason,
    });
    app_ingest::add_range(postgres, "mirror_given_up", &range_json, count).await?;
    Ok(())
}

impl Mirror<'_> {
    /// Ends only with an error of the log or the database.
    async fn forward(&self) -> anyhow::Result<()> {
        let log = &self.context.log;
        // What waits in the log was sent to us only.
        log.register(STREAM, CONSUMER, Start::Oldest).await?;
        loop {
            let start = log.position(STREAM, CONSUMER).await?.committed;
            log.wait_for(STREAM, start).await?;
            let limit = self.settings.read_bytes;
            let mut batch = log.read(STREAM, start, None, limit).await?;
            if let Some(Entry::Record(next)) = batch.entries.get(AT_ONCE) {
                batch.next = next.offset;
                batch.entries.truncate(AT_ONCE);
            }
            let records = batch.entries.into_iter().filter_map(|entry| match entry {
                Entry::Record(record) => Some(record),
                // The consumer reports it.
                Entry::Lost { .. } => None,
            });
            let mut records: Vec<_> = records.collect();
            let heads: Vec<_> = records
                .iter()
                .filter_map(|record| Some((record.offset, Head::decode(&record.payload).ok()?.0)))
                .collect();
            let uploads: Vec<_> = heads.iter().map(|(offset, head)| (*offset, head)).collect();
            // Those that are not stored here either.
            let postgres = &self.context.postgres;
            let repeats = repeats::find(postgres, Reader::Mirror, &uploads).await?;
            records.retain(|record| !repeats.contains(&record.offset));
            let sends = futures::stream::iter(records.into_iter().map(|record| self.send(record)));
            let results: Vec<_> = sends.buffer_unordered(AT_ONCE).collect().await;
            let mut missing: Vec<_> = results.into_iter().flatten().collect();
            missing.sort_unstable();
            for (offset, reason) in missing {
                tracing::warn!(
                    offset,
                    reason,
                    "an upload of logs may be missing in the mirror"
                );
                note(self.context, offset..offset + 1, &reason).await?;
            }
            log.commit(STREAM, CONSUMER, batch.next).await?;
        }
    }

    /// Sends one upload until there is an answer. Returns why it may not be there.
    async fn send(&self, record: Record) -> Option<(Offset, String)> {
        let offset = record.offset;
        let because = |reason: &str| Some((offset, reason.to_owned()));
        let marker = self.marker.to_owned();
        let body = tokio::task::spawn_blocking(move || prepare(&record, &marker)).await;
        let (head, body) = match body {
            Ok(Ok(Some(ready))) => ready,
            Ok(Ok(None)) => {
                tracing::warn!(
                    offset,
                    "MIRROR_URL leads back to this server: logs not forwarded"
                );
                return None;
            }
            Ok(Err(_)) | Err(_) => return because("unreadable"),
        };
        let mut pause = self.settings.retry / 60;
        let mut failures = 0;
        loop {
            let wait = match self.post(&head, body.clone()).await {
                Answer::Accepted => return None,
                Answer::Refused(status) => return because(&format!("refused with {status}")),
                Answer::Unknown => return because("no clear answer"),
                Answer::Failed(status) => {
                    failures += 1;
                    if failures >= FAILURES {
                        return because(&format!("failed with {status}"));
                    }
                    None
                }
                Answer::Later(wait) => wait,
            };
            // Its wish counts, but not for hours.
            let wait = wait.unwrap_or_default().min(self.settings.retry * 5);
            sleep(pause.max(wait)).await;
            pause = (pause * 2).min(self.settings.retry);
        }
    }

    async fn post(&self, head: &Head, body: Vec<u8>) -> Answer {
        let path = match head.signal {
            Signal::Logs => "logs",
            Signal::Traces => "traces",
        };
        // Not every marker can be a header.
        let marker = HeaderValue::from_str(self.marker);
        let marker = marker.unwrap_or(HeaderValue::from_static("yes"));
        let request = self
            .http
            .post(format!("{}/i/v1/{path}", self.url))
            .bearer_auth(&head.token)
            .header(CONTENT_TYPE, "application/x-protobuf")
            .header(CONTENT_ENCODING, "gzip")
            .header("X-Mirrored-By", marker)
            .body(body);
        match request.send().await {
            Ok(response) => {
                let wait = response.headers().get(RETRY_AFTER);
                let wait = wait.and_then(|value| value.to_str().ok()?.trim().parse().ok());
                let wait = wait.map(Duration::from_secs);
                match response.status().as_u16() {
                    200..=299 => Answer::Accepted,
                    status @ (400 | 401 | 413 | 415 | 422) => Answer::Refused(status),
                    500 => Answer::Failed(500),
                    504 => Answer::Unknown,
                    // Also 404, from a wrong address or something in between.
                    status => {
                        tracing::warn!(status, "the old PostHog takes no logs now");
                        Answer::Later(wait)
                    }
                }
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

    /// The log keeps what is not sent yet. If it got full, intake would have to refuse new
    /// logs, so the mirror gives way before that.
    async fn until_in_the_way(&self) {
        let mut check = tokio::time::interval(self.settings.check);
        loop {
            check.tick().await;
            // See `disk_log::Config::new`.
            let limit = self.context.config.log_max_bytes / 5;
            if let Some((used, by_mirror)) = self.held().await
                && used >= limit / 10 * 8
                && by_mirror >= limit / 20
            {
                return;
            }
        }
    }

    /// Bytes of the log that are still needed, and those that only the mirror needs.
    async fn held(&self) -> Option<(u64, u64)> {
        let log = &self.context.log;
        let stored = log.position(STREAM, Consumer::Ingest).await.ok()?.committed;
        let sent = log.position(STREAM, CONSUMER).await.ok()?.committed;
        let directory = self.context.config.data_dir.join("log").join(STREAM.name());
        let sizes = tokio::task::spawn_blocking(move || {
            let used = app_ingest::size_from(&directory, sent.min(stored));
            (
                used,
                used - app_ingest::size_from(&directory, stored).min(used),
            )
        });
        sizes.await.ok()
    }

    async fn give_up_half(&self) -> anyhow::Result<()> {
        let log = &self.context.log;
        let start = log.position(STREAM, CONSUMER).await?.committed;
        let end = log.position(STREAM, Consumer::Ingest).await?.committed;
        if end <= start {
            return Ok(());
        }
        let next = start + (end - start).div_ceil(2);
        tracing::error!(
            first = start,
            end = next,
            "the log is nearly full, so these uploads of logs are not forwarded"
        );
        note(self.context, start..next, "the log was nearly full").await?;
        log.reset(STREAM, CONSUMER, Start::At(next)).await?;
        Ok(())
    }
}

fn attribute(key: &str, value: impl Into<String>) -> KeyValue {
    KeyValue {
        key: key.into(),
        value: Some(AnyValue {
            value: Some(Any::Text(value.into())),
        }),
    }
}

/// Puts the marker on a resource. `false` if it has it already: we sent it ourselves.
fn mark(resource: &mut Option<Resource>, marker: &str) -> bool {
    let resource = resource.get_or_insert_default();
    let own = attribute(MIRRORED_BY, marker);
    if resource.attributes.contains(&own) {
        return false;
    }
    resource.attributes.retain(|one| one.key != MIRRORED_BY);
    resource.attributes.push(own);
    true
}

/// The time that we have stored, as the old instance would take a missing one from the
/// moment when it arrives there.
fn nanos(time: DateTime<Utc>, given: u64) -> u64 {
    let sent = DateTime::from_timestamp_nanos(given.cast_signed());
    if given != 0 && sent.timestamp_micros() == time.timestamp_micros() {
        return given;
    }
    let nanos = time.timestamp_nanos_opt().unwrap_or_default();
    u64::try_from(nanos).unwrap_or_default()
}

type Ready = Option<(Head, Vec<u8>)>;

/// The upload as protobuf with the marks. `None` if all of it came from us.
fn prepare(record: &Record, marker: &str) -> anyhow::Result<Ready> {
    let wrong = |_| anyhow::anyhow!("the body cannot be read");
    let (head, body) = Head::decode(&record.payload)?;
    let body = head.body(&body)?;
    let mut index = 0;
    let mut stamp =
        |attributes: &mut Vec<KeyValue>, times: &mut dyn FnMut(DateTime<Utc>), given| {
            attributes.retain(|one| one.key != MIRRORED_ID);
            // The number counts every record, as it does when they are stored.
            attributes.push(attribute(MIRRORED_ID, row_id(&head, index).to_string()));
            index += 1;
            let mut original = BTreeMap::new();
            times(head.time(given, &mut original));
            attributes.extend(
                original
                    .iter()
                    .map(|(key, value)| attribute(key, value.as_str())),
            );
        };
    let body = match head.signal {
        Signal::Logs => {
            let mut request: LogsRequest = otlp::parse(&body).map_err(wrong)?;
            let mut is_ours = vec![];
            for group in &mut request.resource_logs {
                is_ours.push(!mark(&mut group.resource, marker));
                for log in group
                    .scope_logs
                    .iter_mut()
                    .flat_map(|scope| &mut scope.log_records)
                {
                    let given = match log.time_unix_nano {
                        0 => log.observed_time_unix_nano,
                        given => given,
                    };
                    let time = &mut log.time_unix_nano;
                    stamp(
                        &mut log.attributes,
                        &mut |own| *time = nanos(own, given),
                        given,
                    );
                }
            }
            let mut ours = is_ours.into_iter();
            request
                .resource_logs
                .retain(|_| !ours.next().unwrap_or(false));
            if request.resource_logs.is_empty() {
                return Ok(None);
            }
            request.encode_to_vec()
        }
        Signal::Traces => {
            let mut request: TracesRequest = otlp::parse(&body).map_err(wrong)?;
            let mut is_ours = vec![];
            for group in &mut request.resource_spans {
                is_ours.push(!mark(&mut group.resource, marker));
                for span in group
                    .scope_spans
                    .iter_mut()
                    .flat_map(|scope| &mut scope.spans)
                {
                    let given = span.start_time_unix_nano;
                    let length = span.end_time_unix_nano.saturating_sub(given);
                    let (start, end) =
                        (&mut span.start_time_unix_nano, &mut span.end_time_unix_nano);
                    let mut set = |own| {
                        *start = nanos(own, given);
                        *end = *start + if given == 0 { 0 } else { length };
                    };
                    stamp(&mut span.attributes, &mut set, given);
                }
            }
            let mut ours = is_ours.into_iter();
            request
                .resource_spans
                .retain(|_| !ours.next().unwrap_or(false));
            if request.resource_spans.is_empty() {
                return Ok(None);
            }
            request.encode_to_vec()
        }
    };
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&body)?;
    Ok(Some((head, encoder.finish()?)))
}
