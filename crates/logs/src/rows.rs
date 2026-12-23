//! From uploads to rows of ClickHouse. The same upload always gives the same rows, so
//! that a batch that is sent again after a crash is recognised.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::hash::{Hash as _, Hasher as _};

use app_core::ids::TeamId;
use chrono::{DateTime, TimeDelta, Utc};
use serde::Serialize;
use serde::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};
use serde_json::json;
use serde_json::value::RawValue;
use siphasher::sip::SipHasher13;
use uuid::Uuid;

use crate::import::{OldLog, OldSpan};
use crate::otlp::{
    self, Any, AnyValue, KeyValue, LogRecord, LogsRequest, Resource, Scope, Span, TracesRequest,
};
use crate::record::{Head, Signal};
use crate::sampling::{Buckets, Rules, Subject};

/// Attribute with the time that the client gave, if it was replaced. PostHog's name.
pub const ORIGINAL_TIMESTAMP: &str = "posthog.original_timestamp";
/// Longer names and values are not suggested in filters.
const MAX_SUGGESTED: usize = 256;
const ROW_OVERHEAD: usize = 512;
/// Names, quotes and the time of an event or a link of a span, in a JSON text.
const EVENT: usize = 96;
const LINK: usize = 72;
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

/// In the order of the names, like all JSON here.
#[derive(Serialize)]
struct EventJson {
    attributes: Attributes,
    name: String,
    timestamp: Option<String>,
}

#[derive(Serialize)]
struct LinkJson {
    attributes: Attributes,
    span_id: String,
    trace_id: String,
}

/// One after the other: an empty event has two bytes in an upload, and as a value hundreds.
fn json_list(items: impl Iterator<Item = impl Serialize>) -> serde_json::Result<String> {
    let mut out = vec![b'['];
    for (n, item) in items.enumerate() {
        if n > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut out, &item)?;
    }
    out.push(b']');
    String::from_utf8(out).map_err(serde::ser::Error::custom)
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
    // Only once for all rows, since it can be long and in many of them.
    let of_resource = |resource: &Option<Resource>| {
        // The name of the service has a column of its own too.
        let own = |pair: &&KeyValue| pair.key == "service.name";
        let again = |value: &AnyValue| otlp_size(value) + of_value(value, 1);
        let size = |one: &Resource| {
            let service = one.attributes.iter().rfind(own);
            let service = service.and_then(|pair| pair.value.as_ref());
            otlp_size(one) + of_pairs(&one.attributes, 1) + service.map_or(0, again)
        };
        resource.as_ref().map_or(0, size)
    };
    let of_scope = |scope: &Option<Scope>| {
        let size = |one: &Scope| otlp_size(one) + escapes(&one.name, 1) + escapes(&one.version, 1);
        scope.as_ref().map_or(0, size)
    };
    match signal {
        Signal::Logs => {
            let request: LogsRequest = otlp::parse(body)?;
            for source in &request.resource_logs {
                let resource = of_resource(&source.resource);
                for scope in &source.scope_logs {
                    let shared = ROW_OVERHEAD + resource + of_scope(&scope.scope);
                    for log in &scope.log_records {
                        let body = log.body.as_ref().map_or(0, |body| of_value(body, 1));
                        sum += shared + otlp_size(log) + body;
                        sum += of_pairs(&log.attributes, 1) + escapes(&log.event_name, 1);
                        is_unique |=
                            is_exact(log.time_unix_nano) || is_exact(log.observed_time_unix_nano);
                    }
                }
            }
        }
        Signal::Traces => {
            let request: TracesRequest = otlp::parse(body)?;
            for source in &request.resource_spans {
                let resource = of_resource(&source.resource);
                for scope in &source.scope_spans {
                    let shared = ROW_OVERHEAD + resource + of_scope(&scope.scope);
                    for span in &scope.spans {
                        sum += shared + otlp_size(span) + of_pairs(&span.attributes, 1);
                        sum += escapes(&span.name, 1) + escapes(&span.trace_state, 1);
                        let status = span.status.as_ref();
                        sum += status.map_or(0, |status| escapes(&status.message, 1));
                        // They are a JSON text in the row.
                        for event in &span.events {
                            sum += EVENT + escapes(&event.name, 2);
                            sum += of_pairs(&event.attributes, 2);
                        }
                        let links = span.links.iter();
                        sum += links
                            .map(|link| LINK + of_pairs(&link.attributes, 2))
                            .sum::<usize>();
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

/// With quotes and names of fields. Without what [`escapes`] says.
fn otlp_size(message: &impl prost::Message) -> usize {
    message.encoded_len() * 2
}

/// What a text takes in a row besides twice its bytes, if it is in `depth` JSON texts, one
/// inside of the other: a control character takes six bytes, and each backslash of the inner
/// text is two in the outer one.
fn escapes(text: &str, depth: u32) -> usize {
    let inner = 1 << (depth - 1);
    let size = |byte: u8| match byte {
        b'"' | b'\\' => 2 * inner,
        b'\n' | b'\r' | b'\t' | 8 | 12 => 1 + inner,
        0..32 => 5 + inner,
        _ => 1,
    };
    text.bytes().map(|byte| size(byte).max(2) - 2).sum()
}

fn of_pairs(pairs: &[KeyValue], depth: u32) -> usize {
    let value = |pair: &KeyValue| {
        pair.value
            .as_ref()
            .map_or(0, |value| of_value(value, depth))
    };
    let sizes = pairs
        .iter()
        .map(|pair| escapes(&pair.key, depth) + value(pair));
    sizes.sum()
}

/// Lists and objects are a JSON text of their own, however deep they are.
fn of_value(value: &AnyValue, depth: u32) -> usize {
    match &value.value {
        Some(Any::Text(text)) => escapes(text, depth),
        Some(value) => of_nested(value, depth + 1),
        None => 0,
    }
}

fn of_nested(value: &Any, depth: u32) -> usize {
    let one = |value: &AnyValue| {
        value
            .value
            .as_ref()
            .map_or(0, |value| of_nested(value, depth))
    };
    match value {
        Any::Text(text) => escapes(text, depth),
        Any::Array(list) => list.values.iter().map(one).sum(),
        Any::Map(map) => {
            let sizes = map
                .values
                .iter()
                .map(|pair| escapes(&pair.key, depth) + pair.value.as_ref().map_or(0, one));
            sizes.sum()
        }
        _ => 0,
    }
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
        let events = span.events.into_iter().map(|event| EventJson {
            attributes: map(event.attributes),
            name: event.name,
            timestamp: from_nanos(event.time_unix_nano).map(|time| time.to_rfc3339()),
        });
        let links = span.links.into_iter().map(|link| LinkJson {
            attributes: map(link.attributes),
            span_id: hex::<8>(&link.span_id),
            trace_id: hex::<16>(&link.trace_id),
        });
        let (events, links) = (json_list(events)?, json_list(links)?);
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
    use serde_json::Value;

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

    fn text(count: usize) -> Value {
        json!({"stringValue": "\u{1}\"\\\n".repeat(count)})
    }

    fn check(signal: Signal, request: &Value) -> Rows {
        let body = serde_json::to_vec(request).unwrap();
        let estimate = estimate(signal, &body).unwrap();
        let head = Head {
            id: Uuid::nil(),
            is_by_content: true,
            token: "a".into(),
            signal,
            received_at: Utc::now(),
            max_age_days: 1,
            row_bytes: estimate.row_bytes,
            body_bytes: body.len(),
        };
        let target = Target {
            team: TeamId(1),
            logs_days: 1,
            traces_days: 1,
        };
        let mut rows = Rows::default();
        rows.add(&head, &body, &target, &Rules::default()).unwrap();
        let made = rows.logs.len() + rows.spans.len();
        // About the same.
        let estimate = estimate.row_bytes;
        assert!(
            made > 0 && made < estimate + estimate / 20,
            "{made} {estimate}"
        );
        assert!(estimate < made * 3, "{made} {estimate}");
        rows
    }

    /// Each suggestion has the name of its service.
    #[test]
    fn a_long_name_of_a_service_is_not_repeated_for_each_attribute() {
        let attributes: Vec<Value> = (0..1000)
            .map(|n| json!({"key": format!("k{n}"), "value": {"stringValue": "v"}}))
            .collect();
        let service =
            json!([{"key": "service.name", "value": {"stringValue": "s".repeat(50_000)}}]);
        let mut rows = check(
            Signal::Logs,
            &json!({"resourceLogs": [{"resource": {"attributes": service}, "scopeLogs": [{
                "logRecords": [{"attributes": attributes}]}]}]}),
        );
        let bytes = rows.suggestions().len();
        assert!((10_000..1_000_000).contains(&bytes), "{bytes}");
    }

    /// 400 KB with 5,000 attributes took over 2 GB, again after each start.
    #[test]
    fn the_name_of_a_service_is_not_repeated_wherever_the_attributes_are() {
        let many: Vec<Value> = (0..5000)
            .map(|n| json!({"key": format!("k{n}"), "value": {"stringValue": "v"}}))
            .collect();
        let name = json!({"key": "service.name", "value": {"stringValue": "s".repeat(400_000)}});
        let mut with_many = many.clone();
        with_many.push(name.clone());
        for (signal, all, group, row) in [
            (Signal::Logs, "resourceLogs", "scopeLogs", "logRecords"),
            (Signal::Traces, "resourceSpans", "scopeSpans", "spans"),
        ] {
            for (resource, own) in [(json!([name]), json!(many)), (json!(with_many), json!([]))] {
                let mut rows = check(
                    signal,
                    &json!({all: [{"resource": {"attributes": resource},
                        group: [{row: [{"attributes": own}]}]}]}),
                );
                assert!(rows.suggestions.len() >= 5000, "{all}");
                assert!(rows.suggested < 8_000_000, "{all}: {}", rows.suggested);
                let bytes = rows.suggestions().len();
                assert!((100_000..3_000_000).contains(&bytes), "{all}: {bytes}");
            }
        }
    }

    #[test]
    fn events_and_links_of_a_span_are_the_same_json() {
        let attributes = json!([{"key": "b", "value": {"stringValue": "\""}},
            {"key": "a", "value": {"intValue": "1"}}]);
        let mut request = json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
            "events": [{"name": "e", "timeUnixNano": "1000000000", "attributes": attributes}, {}],
            "links": [{"traceId": "0102030405060708090a0b0c0d0e0f10", "spanId": "0102030405060708",
                "attributes": attributes}]}]}]}]});
        let rows = check(Signal::Traces, &request);
        let row: Value = serde_json::from_slice(&rows.spans).unwrap();
        assert_eq!(
            row["events"],
            r#"[{"attributes":{"a":"1","b":"\""},"name":"e","timestamp":"1970-01-01T00:00:01+00:00"},{"attributes":{},"name":"","timestamp":null}]"#
        );
        assert_eq!(
            row["links"],
            r#"[{"attributes":{"a":"1","b":"\""},"span_id":"0102030405060708","trace_id":"0102030405060708090A0B0C0D0E0F10"}]"#
        );
        // Tiny ones are in the estimate with what they take.
        let span = &mut request["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        *span = json!({"events": vec![json!({}); 20_000], "links": vec![json!({}); 20_000]});
        check(Signal::Traces, &request);
    }

    #[test]
    fn suggestions_of_a_batch_have_a_limit() {
        let mut rows = Rows::default();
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

    /// Terminals and binary data give logs many of them.
    #[test]
    fn rows_with_control_characters_are_not_longer_than_the_estimate() {
        let nested = json!({"arrayValue": {"values": [text(3000), {"kvlistValue": {"values": [
            {"key": "\u{1}".repeat(1000), "value": text(3000)}]}}]}});
        let pairs = json!([{"key": "service.name", "value": text(3000)},
            {"key": "b", "value": nested}]);
        for body in [text(5000), nested.clone()] {
            check(
                Signal::Logs,
                &json!({"resourceLogs": [{"resource": {"attributes": pairs}, "scopeLogs": [{
                    "scope": {"name": "\u{1}".repeat(1000)},
                    "logRecords": [{"body": body, "attributes": pairs}, {"body": body}]}]}]}),
            );
        }
        check(
            Signal::Traces,
            &json!({"resourceSpans": [{"scopeSpans": [{"spans": [{"name": "\u{1}".repeat(1000),
                "attributes": pairs, "status": {"message": "\u{1}".repeat(1000)},
                "events": [{"name": "\u{1}".repeat(1000), "attributes": pairs}],
                "links": [{"attributes": pairs}]}]}]}]}),
        );
    }
}
