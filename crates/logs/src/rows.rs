//! From uploads to rows of ClickHouse. The same upload always gives the same rows, so
//! that a batch that is sent again after a crash is recognised.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::hash::{Hash as _, Hasher as _};

use app_core::ids::TeamId;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use serde::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use siphasher::sip::SipHasher13;
use uuid::Uuid;

use crate::import::{OldLog, OldSpan};
use crate::otlp::{
    self, AnyValue, KeyValue, LogRecord, LogsRequest, Resource, Scope, Span, TracesRequest,
};
use crate::record::{Head, Signal};
use crate::sampling::{Buckets, Rules, Subject};

/// Attribute with the time that the client gave, if it was replaced. PostHog's name.
pub const ORIGINAL_TIMESTAMP: &str = "posthog.original_timestamp";
/// Longer names and values are not suggested in filters.
const MAX_SUGGESTED: usize = 256;
const ROW_OVERHEAD: usize = 512;
/// Of all suggestions of a batch, once as they are and once as rows. The others come again with
/// later logs, or are missing in the lists of filters. No log is lost by it.
const MAX_SUGGESTIONS: usize = 32 << 20;

type Attributes = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub team: TeamId,
    pub logs_days: u32,
    pub traces_days: u32,
}

#[derive(Default)]
pub struct Rows {
    pub logs: Vec<u8>,
    pub spans: Vec<u8>,
    pub log_count: usize,
    pub span_count: usize,
    /// Limits of rules that leave out a part.
    pub buckets: Buckets,
    suggestions: BTreeMap<Suggestion, (u64, i64)>,
    /// About the bytes of all suggestions.
    suggested: usize,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Suggestion {
    team: TeamId,
    kind: &'static str,
    hour: i64,
    key: String,
    value: String,
    service: String,
}

#[derive(Serialize)]
struct LogRow<'a> {
    team_id: TeamId,
    uuid: Uuid,
    timestamp: String,
    observed_timestamp: &'a str,
    trace_id: String,
    span_id: String,
    trace_flags: u32,
    body: String,
    severity_text: &'a str,
    severity_number: i32,
    service_name: &'a str,
    attributes: Attributes,
    resource_attributes: &'a Attributes,
    resource_fingerprint: u64,
    instrumentation_scope: &'a str,
    event_name: String,
    bytes: usize,
    expires_at: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_copy: bool,
}

#[derive(Serialize)]
struct SpanRow<'a> {
    team_id: TeamId,
    uuid: Uuid,
    trace_id: String,
    span_id: String,
    parent_span_id: String,
    is_root_span: bool,
    trace_state: String,
    name: String,
    kind: i32,
    flags: u32,
    timestamp: String,
    end_time: String,
    duration_nano: u64,
    observed_timestamp: &'a str,
    service_name: &'a str,
    attributes: Attributes,
    resource_attributes: &'a Attributes,
    resource_fingerprint: u64,
    instrumentation_scope: &'a str,
    status_code: i32,
    status_message: String,
    events: String,
    links: String,
    bytes: usize,
    expires_at: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_copy: bool,
}

/// What all records of one source share.
struct Source {
    attributes: Attributes,
    fingerprint: u64,
    service: String,
}

impl Source {
    fn new(resource: Option<Resource>) -> Self {
        let attributes = map(resource.unwrap_or_default().attributes);
        let service = attributes.get("service.name").cloned().unwrap_or_default();
        Self::known(attributes, service)
    }

    fn known(attributes: Attributes, service: String) -> Self {
        let mut hasher = SipHasher13::new();
        attributes.hash(&mut hasher);
        Self {
            fingerprint: hasher.finish(),
            service,
            attributes,
        }
    }
}

fn map(attributes: Vec<KeyValue>) -> Attributes {
    let text = |value: Option<AnyValue>| value.map_or_else(String::new, AnyValue::into_attribute);
    let pairs = attributes
        .into_iter()
        .map(|pair| (pair.key, text(pair.value)));
    pairs.collect()
}

fn scope(scope: Option<Scope>) -> String {
    scope.map_or_else(String::new, |scope| {
        format!("{}@{}", scope.name, scope.version)
    })
}

fn size(attributes: &Attributes) -> usize {
    attributes
        .iter()
        .map(|(key, value)| key.len() + value.len())
        .sum()
}

/// Upper-case hex as PostHog's API gives it. Zeros if the length is wrong.
fn hex<const LENGTH: usize>(id: &[u8]) -> String {
    let id: [u8; LENGTH] = id.try_into().unwrap_or([0; LENGTH]);
    id.iter().map(|byte| format!("{byte:02X}")).collect()
}

/// Text of a `DateTime64(6)`.
pub fn write_time(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

fn from_nanos(nanos: u64) -> Option<DateTime<Utc>> {
    let nanos = i64::try_from(nanos).ok().filter(|nanos| *nanos != 0)?;
    Some(DateTime::from_timestamp_nanos(nanos))
}

/// Of the rows of one upload, in the order in which they came: ClickHouse sorts ids by
/// their second half, so records with the same time keep their order.
pub fn row_id(head: &Head, index: usize) -> Uuid {
    let (_, random) = head.id.as_u64_pair();
    let time = head.received_at.timestamp_millis() as u64;
    let first = time << 16 | 0x7000 | (random >> 32 & 0xfff);
    let second = 1 << 63 | (index as u64 & 0x3fff_ffff) << 32 | random & 0xffff_ffff;
    Uuid::from_u64_pair(first, second)
}

impl Head {
    /// The time of a record, which is that of arrival if the client's is far off. Then the
    /// attributes keep the original.
    pub fn time(&self, nanos: u64, attributes: &mut Attributes) -> DateTime<Utc> {
        let Some(time) = from_nanos(nanos) else {
            return self.received_at;
        };
        let oldest = self.received_at - TimeDelta::days(self.max_age_days.into());
        if time >= oldest && time <= self.received_at + TimeDelta::days(1) {
            return time;
        }
        attributes.insert(ORIGINAL_TIMESTAMP.into(), time.to_rfc3339());
        self.received_at
    }
}

/// ClickHouse's `DateTime` ends in 2106.
fn expiry(time: DateTime<Utc>, days: u32) -> i64 {
    (time.timestamp() + i64::from(days) * 86_400).clamp(0, u32::MAX.into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    /// About the size of the rows that a request gives. Each repeats its source.
    pub row_bytes: usize,
    /// Whether something in it is there only once, so that another request with the same
    /// content is a repeat: an id of a span, or a time that is not just a whole second. Two
    /// lines without that can be the same and still two.
    pub is_unique: bool,
}

fn is_exact(nanos: u64) -> bool {
    !nanos.is_multiple_of(1_000_000_000)
}

pub fn estimate(signal: Signal, body: &[u8]) -> Result<Estimate, String> {
    let mut sum = 0;
    let mut is_unique = false;
    let mut add = |resource: &Option<Resource>, scope: &Option<Scope>, own: usize| {
        let resource = resource.as_ref().map_or(0, otlp_size);
        let scope = scope.as_ref().map_or(0, otlp_size);
        sum += ROW_OVERHEAD + resource + scope + own;
    };
    match signal {
        Signal::Logs => {
            let request: LogsRequest = otlp::parse(body)?;
            for source in &request.resource_logs {
                for scope in &source.scope_logs {
                    for log in &scope.log_records {
                        add(&source.resource, &scope.scope, otlp_size(log));
                        is_unique |=
                            is_exact(log.time_unix_nano) || is_exact(log.observed_time_unix_nano);
                    }
                }
            }
        }
        Signal::Traces => {
            let request: TracesRequest = otlp::parse(body)?;
            for source in &request.resource_spans {
                for scope in &source.scope_spans {
                    for span in &scope.spans {
                        add(&source.resource, &scope.scope, otlp_size(span));
                        is_unique |= is_exact(span.start_time_unix_nano)
                            || span.span_id.iter().any(|byte| *byte != 0);
                    }
                }
            }
        }
    }
    Ok(Estimate {
        row_bytes: sum,
        is_unique,
    })
}

/// With quotes and names of fields.
fn otlp_size(message: &impl prost::Message) -> usize {
    message.encoded_len() * 2
}

impl Rows {
    pub fn new(buckets: Buckets) -> Self {
        Self {
            buckets,
            ..Self::default()
        }
    }

    /// `rules` are those of the project for this kind of data.
    pub fn add(
        &mut self,
        head: &Head,
        body: &[u8],
        target: &Target,
        rules: &Rules,
    ) -> anyhow::Result<()> {
        let wrong = |_| anyhow::anyhow!("the body cannot be read");
        let observed = write_time(head.received_at);
        let mut index = 0;
        match head.signal {
            Signal::Logs => {
                let request: LogsRequest = otlp::parse(body).map_err(wrong)?;
                for group in request.resource_logs {
                    let source = Source::new(group.resource);
                    let mut hours = BTreeMap::new();
                    for group in group.scope_logs {
                        let scope = scope(group.scope);
                        for log in group.log_records {
                            let row = (row_id(head, index), observed.as_str(), scope.as_str());
                            let time = self.log(head, target, rules, &source, row, log)?;
                            if let Some(time) = time {
                                *hours.entry(hour(time)).or_default() += 1;
                            }
                            index += 1;
                        }
                    }
                    self.suggest_source("resource", target.team, &source, &hours, target.logs_days);
                }
            }
            Signal::Traces => {
                let request: TracesRequest = otlp::parse(body).map_err(wrong)?;
                for group in request.resource_spans {
                    let source = Source::new(group.resource);
                    let mut hours = BTreeMap::new();
                    for group in group.scope_spans {
                        let scope = scope(group.scope);
                        for span in group.spans {
                            let row = (row_id(head, index), observed.as_str(), scope.as_str());
                            let time = self.span(head, target, rules, &source, row, span)?;
                            if let Some(time) = time {
                                *hours.entry(hour(time)).or_default() += 1;
                            }
                            index += 1;
                        }
                    }
                    let days = target.traces_days;
                    self.suggest_source("span_resource", target.team, &source, &hours, days);
                }
            }
        }
        Ok(())
    }

    /// `None` if a rule leaves it out.
    #[allow(clippy::too_many_arguments)]
    fn log(
        &mut self,
        head: &Head,
        target: &Target,
        rules: &Rules,
        source: &Source,
        (uuid, observed_timestamp, instrumentation_scope): (Uuid, &str, &str),
        log: LogRecord,
    ) -> serde_json::Result<Option<DateTime<Utc>>> {
        let mut attributes = map(log.attributes);
        let nanos = match log.time_unix_nano {
            0 => log.observed_time_unix_nano,
            nanos => nanos,
        };
        let time = head.time(nanos, &mut attributes);
        let body = log.body.map_or_else(String::new, AnyValue::into_text);
        let (severity_text, severity_number) =
            severity(log.severity_number, &log.severity_text, &body);
        let bytes = body.len() + size(&attributes) + size(&source.attributes);
        let subject = Subject {
            id: uuid,
            service: &source.service,
            level: Some(severity_text),
            body: Some(&body),
            span: None,
            trace: &log.trace_id,
            attributes: &attributes,
            resource: &source.attributes,
            bytes,
        };
        if !rules.keeps(&subject, head.received_at, &mut self.buckets) {
            return Ok(None);
        }
        let expires_at = expiry(time, target.logs_days);
        self.suggest(
            "log",
            target.team,
            &source.service,
            time,
            &attributes,
            expires_at,
        );
        let row = LogRow {
            team_id: target.team,
            uuid,
            timestamp: write_time(time),
            observed_timestamp,
            trace_id: hex::<16>(&log.trace_id),
            span_id: hex::<8>(&log.span_id),
            trace_flags: log.flags,
            body,
            severity_text,
            severity_number,
            service_name: &source.service,
            attributes,
            resource_attributes: &source.attributes,
            resource_fingerprint: source.fingerprint,
            instrumentation_scope,
            event_name: log.event_name,
            bytes,
            expires_at,
            is_copy: false,
        };
        serde_json::to_writer(&mut self.logs, &row)?;
        self.logs.push(b'\n');
        self.log_count += 1;
        Ok(Some(time))
    }

    /// `None` if a rule leaves it out.
    #[allow(clippy::too_many_arguments)]
    fn span(
        &mut self,
        head: &Head,
        target: &Target,
        rules: &Rules,
        source: &Source,
        (uuid, observed_timestamp, instrumentation_scope): (Uuid, &str, &str),
        span: Span,
    ) -> serde_json::Result<Option<DateTime<Utc>>> {
        let mut attributes = map(span.attributes);
        let time = head.time(span.start_time_unix_nano, &mut attributes);
        let (start, end) = (span.start_time_unix_nano, span.end_time_unix_nano);
        let duration = if start == 0 {
            0
        } else {
            end.saturating_sub(start)
        };
        // Longer than a year is a broken clock.
        let duration = duration.min(366 * 86_400 * 1_000_000_000);
        let end = time + TimeDelta::nanoseconds(duration.cast_signed());
        let bytes = span.name.len() + size(&attributes) + size(&source.attributes);
        let code = span.status.as_ref().map_or(0, |status| status.code);
        let subject = Subject {
            id: uuid,
            service: &source.service,
            level: None,
            body: None,
            span: Some((&span.name, span.kind, code)),
            trace: &span.trace_id,
            attributes: &attributes,
            resource: &source.attributes,
            bytes,
        };
        if !rules.keeps(&subject, head.received_at, &mut self.buckets) {
            return Ok(None);
        }
        let expires_at = expiry(time, target.traces_days);
        self.suggest(
            "span",
            target.team,
            &source.service,
            time,
            &attributes,
            expires_at,
        );
        let events: Vec<Value> = span
            .events
            .into_iter()
            .map(|event| {
                let time = from_nanos(event.time_unix_nano).map(|time| time.to_rfc3339());
                json!({"name": event.name, "timestamp": time, "attributes": map(event.attributes)})
            })
            .collect();
        let links: Vec<Value> = span
            .links
            .into_iter()
            .map(|link| {
                json!({"trace_id": hex::<16>(&link.trace_id), "span_id": hex::<8>(&link.span_id),
                    "attributes": map(link.attributes)})
            })
            .collect();
        let (events, links) = (
            serde_json::to_string(&events)?,
            serde_json::to_string(&links)?,
        );
        let status = span.status.unwrap_or_default();
        let row = SpanRow {
            team_id: target.team,
            uuid,
            trace_id: hex::<16>(&span.trace_id),
            span_id: hex::<8>(&span.span_id),
            parent_span_id: hex::<8>(&span.parent_span_id),
            is_root_span: span.parent_span_id.iter().all(|byte| *byte == 0),
            trace_state: span.trace_state,
            name: span.name,
            kind: span.kind,
            flags: span.flags,
            timestamp: write_time(time),
            end_time: write_time(end),
            duration_nano: duration,
            observed_timestamp,
            service_name: &source.service,
            attributes,
            resource_attributes: &source.attributes,
            resource_fingerprint: source.fingerprint,
            instrumentation_scope,
            status_code: status.code,
            status_message: status.message,
            bytes: bytes + events.len() + links.len(),
            events,
            links,
            expires_at,
            is_copy: false,
        };
        serde_json::to_writer(&mut self.spans, &row)?;
        self.spans.push(b'\n');
        self.span_count += 1;
        Ok(Some(time))
    }

    pub fn old_log(&mut self, target: &Target, log: OldLog) -> serde_json::Result<()> {
        let source = Source::known(log.resource_attributes, log.service_name);
        let time = log.timestamp;
        let expires_at = expiry(time, target.logs_days);
        let hours = BTreeMap::from([(hour(time), 1)]);
        self.suggest(
            "log",
            target.team,
            &source.service,
            time,
            &log.attributes,
            expires_at,
        );
        self.suggest_source("resource", target.team, &source, &hours, target.logs_days);
        let row = LogRow {
            team_id: target.team,
            uuid: log.uuid,
            timestamp: write_time(time),
            observed_timestamp: &write_time(log.observed),
            trace_id: log.trace_id,
            span_id: log.span_id,
            trace_flags: log.trace_flags,
            bytes: log.body.len() + size(&log.attributes) + size(&source.attributes),
            body: log.body,
            severity_text: &log.severity_text,
            severity_number: log.severity_number,
            service_name: &source.service,
            attributes: log.attributes,
            resource_attributes: &source.attributes,
            resource_fingerprint: source.fingerprint,
            instrumentation_scope: &log.instrumentation_scope,
            event_name: log.event_name,
            expires_at,
            is_copy: true,
        };
        serde_json::to_writer(&mut self.logs, &row)?;
        self.logs.push(b'\n');
        Ok(())
    }

    pub fn old_span(&mut self, target: &Target, span: OldSpan) -> serde_json::Result<()> {
        let source = Source::known(span.resource_attributes, span.service_name);
        let time = span.timestamp;
        let expires_at = expiry(time, target.traces_days);
        let hours = BTreeMap::from([(hour(time), 1)]);
        self.suggest(
            "span",
            target.team,
            &source.service,
            time,
            &span.attributes,
            expires_at,
        );
        self.suggest_source(
            "span_resource",
            target.team,
            &source,
            &hours,
            target.traces_days,
        );
        let duration = (span.end_time - time).num_nanoseconds().unwrap_or(0).max(0);
        let (events, links) = (
            serde_json::to_string(&span.events)?,
            serde_json::to_string(&span.links)?,
        );
        let bytes = span.name.len() + size(&span.attributes) + size(&source.attributes);
        let row = SpanRow {
            team_id: target.team,
            uuid: span.uuid,
            trace_id: span.trace_id,
            span_id: span.span_id,
            is_root_span: span.parent_span_id.bytes().all(|digit| digit == b'0'),
            parent_span_id: span.parent_span_id,
            trace_state: span.trace_state,
            name: span.name,
            kind: span.kind,
            flags: span.flags,
            timestamp: write_time(time),
            end_time: write_time(span.end_time.max(time)),
            duration_nano: duration.cast_unsigned(),
            observed_timestamp: &write_time(span.observed),
            service_name: &source.service,
            attributes: span.attributes,
            resource_attributes: &source.attributes,
            resource_fingerprint: source.fingerprint,
            instrumentation_scope: &span.instrumentation_scope,
            status_code: span.status_code,
            // The other instance does not keep it.
            status_message: String::new(),
            bytes: bytes + events.len() + links.len(),
            events,
            links,
            expires_at,
            is_copy: true,
        };
        serde_json::to_writer(&mut self.spans, &row)?;
        self.spans.push(b'\n');
        Ok(())
    }

    fn suggest(
        &mut self,
        kind: &'static str,
        team: TeamId,
        service: &str,
        time: DateTime<Utc>,
        attributes: &Attributes,
        expires_at: i64,
    ) {
        for (key, value) in attributes {
            self.count(kind, team, service, hour(time), key, value, (1, expires_at));
        }
    }

    fn suggest_source(
        &mut self,
        kind: &'static str,
        team: TeamId,
        source: &Source,
        hours: &BTreeMap<i64, u64>,
        days: u32,
    ) {
        for (&hour, &count) in hours {
            let end = (hour + 3600 + i64::from(days) * 86_400).clamp(0, u32::MAX.into());
            for (key, value) in &source.attributes {
                self.count(kind, team, &source.service, hour, key, value, (count, end));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn count(
        &mut self,
        kind: &'static str,
        team: TeamId,
        service: &str,
        hour: i64,
        key: &str,
        value: &str,
        (count, expires_at): (u64, i64),
    ) {
        if key.is_empty() || key.len() > MAX_SUGGESTED {
            return;
        }
        // The name of the service is in each of them, and can have megabytes.
        let short = |text| {
            if str::len(text) > MAX_SUGGESTED {
                ""
            } else {
                text
            }
        };
        let (value, service) = (short(value), short(service));
        let suggestion = Suggestion {
            team,
            kind,
            hour,
            key: key.into(),
            value: value.into(),
            service: service.into(),
        };
        let entry = match self.suggestions.entry(suggestion) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(place) => {
                let texts = key.len() + value.len() + service.len();
                let size = ROW_OVERHEAD + texts * 2;
                if self.suggested + size > MAX_SUGGESTIONS {
                    return;
                }
                self.suggested += size;
                place.insert((0, 0))
            }
        };
        entry.0 += count;
        entry.1 = entry.1.max(expires_at);
    }

    pub fn suggestions(&mut self) -> Vec<u8> {
        let mut rows = vec![];
        self.suggested = 0;
        for (row, (count, expires_at)) in std::mem::take(&mut self.suggestions) {
            let row = json!({
                "team_id": row.team, "attribute_type": row.kind, "hour": row.hour,
                "attribute_key": row.key, "attribute_value": row.value,
                "service_name": row.service, "attribute_count": count, "expires_at": expires_at,
            });
            rows.extend(row.to_string().into_bytes());
            rows.push(b'\n');
        }
        rows
    }
}

fn hour(time: DateTime<Utc>) -> i64 {
    time.timestamp().div_euclid(3600) * 3600
}

/// The number counts first, then what a JSON body says, then the text.
fn severity(number: i32, text: &str, body: &str) -> (&'static str, i32) {
    let by_number = match number {
        1..=4 => Some("trace"),
        5..=8 => Some("debug"),
        9..=12 => Some("info"),
        13..=16 => Some("warn"),
        17..=20 => Some("error"),
        21..=24 => Some("fatal"),
        _ => None,
    };
    if let Some(text) = by_number {
        return (text, number);
    }
    let text = level_in(body).or_else(|| level(text)).unwrap_or("info");
    let number = match text {
        "trace" => 1,
        "debug" => 5,
        "warn" => 13,
        "error" => 17,
        "fatal" => 21,
        _ => 9,
    };
    (text, number)
}

fn level(text: &str) -> Option<&'static str> {
    Some(match text.trim().to_lowercase().as_str() {
        "critical" | "fatal" | "crit" | "alert" | "emerg" => "fatal",
        "error" | "err" | "eror" => "error",
        "warn" | "warning" => "warn",
        "info" | "information" | "informational" => "info",
        "debug" | "dbug" => "debug",
        "trace" => "trace",
        _ => return None,
    })
}

fn level_in(body: &str) -> Option<&'static str> {
    if !body.trim_start().starts_with('{') {
        return None;
    }
    let keys = [
        "level",
        "severity",
        "log.level",
        "config.log_level",
        "levelname",
    ];
    let found = fields(body, keys)?;
    let text = |raw: &RawValue| serde_json::from_str::<String>(raw.get()).ok();
    found.into_iter().find_map(|raw| level(&text(raw?)?))
}

/// These fields of a JSON object, as they are written. Of several with one name the last one
/// counts. The others are not kept: small values take about 90 times as much memory as their
/// text. `None`: it is no object.
pub(crate) fn fields<'a, const N: usize>(
    json: &'a str,
    names: [&str; N],
) -> Option<[Option<&'a RawValue>; N]> {
    struct Fields<'n, const N: usize>([&'n str; N]);

    impl<'de, const N: usize> Visitor<'de> for Fields<'_, N> {
        type Value = [Option<&'de RawValue>; N];

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut found = [None; N];
            while let Some(key) = map.next_key::<String>()? {
                match self.0.iter().position(|name| *name == key) {
                    Some(at) => found[at] = Some(map.next_value()?),
                    None => _ = map.next_value::<IgnoredAny>()?,
                }
            }
            Ok(found)
        }
    }

    let mut json = serde_json::Deserializer::from_str(json);
    let found = json.deserialize_map(Fields(names)).ok()?;
    json.end().ok()?;
    Some(found)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_level_is_found_in_json() {
        for (body, expected) in [
            (r#"{"level":"warn","severity":"error"}"#, Some("warn")),
            (r#" {"severity":"ERROR","level":3} "#, Some("error")),
            (r#"{"level":"info","lev\u0065l":"error"}"#, Some("error")),
            (r#"{"level":"what","levelname":"Critical"}"#, Some("fatal")),
            (
                r#"{"log.level":"debug","a":{"level":"error"}}"#,
                Some("debug"),
            ),
            (r#"{"a":{"level":"error"}}"#, None),
            (r#"{"level":"error""#, None),
            (r#"{"level":"error"} x"#, None),
            (r#"["level","error"]"#, None),
            ("level error", None),
        ] {
            assert_eq!(level_in(body), expected, "{body}");
        }
        // As values, this would need 900 MB.
        let body = format!(
            r#"{{"a":[{}{{}}],"level":"warn"}}"#,
            r#"{"":1},"#.repeat(1_400_000)
        );
        assert_eq!(level_in(&body), Some("warn"));
        assert_eq!(
            fields(&body, ["a"]).unwrap()[0].unwrap().get().len(),
            body.len() - 21
        );
    }

    /// A long name of a service is not repeated for each attribute.
    #[test]
    fn suggestions_of_a_batch_have_a_limit() {
        let mut rows = Rows::default();
        let service = "s".repeat(50_000);
        for n in 0..1000 {
            rows.count("log", TeamId(1), &service, 0, &format!("k{n}"), "v", (1, 0));
        }
        let bytes = rows.suggestions().len();
        assert!((10_000..1_000_000).contains(&bytes), "{bytes}");

        for n in 0..200_000 {
            rows.count("log", TeamId(1), "s", 0, &format!("k{n}"), "v", (1, 0));
        }
        // One that is there is still counted.
        rows.count("log", TeamId(1), "s", 0, "k0", "v", (1, 0));
        let text = String::from_utf8(rows.suggestions()).unwrap();
        assert!((10_000..200_000).contains(&text.lines().count()));
        assert!(text.contains("\"attribute_count\":2"));
        rows.count("log", TeamId(1), "s", 0, "new", "v", (1, 0));
        assert!(!rows.suggestions().is_empty());
    }
}
