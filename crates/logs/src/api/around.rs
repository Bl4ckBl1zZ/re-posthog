//! What happened around one log, one trace or one value of an attribute, in one answer. In
//! PostHog's shapes.

use chrono::TimeDelta;

use super::summaries::text_of;
use super::*;
use crate::filters::hex;

const HOURS: i64 = 6;
/// Of a trace, to sum them up.
const SPANS: usize = 2000;
/// Letters of a log in the answer.
const BODY: usize = 300;

/// `30s`, `5m` or `1h`.
fn padding(text: &str) -> Option<TimeDelta> {
    let (count, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let count: i64 = count
        .parse()
        .ok()
        .filter(|count| (0..=86_400).contains(count))?;
    let time = match unit {
        "s" => TimeDelta::seconds(count),
        "m" => TimeDelta::minutes(count),
        "h" => TimeDelta::hours(count),
        _ => return None,
    };
    (time <= TimeDelta::hours(HOURS)).then_some(time)
}

fn time_of(value: &Value, name: &str) -> Result<DateTime<Utc>, ApiError> {
    let time = value
        .as_str()
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok());
    let time = time.map(|time| time.to_utc());
    // A database cannot take any year.
    let time = time.filter(|time| (0..=4_000_000_000).contains(&time.timestamp()));
    time.ok_or_else(|| ApiError::invalid(name, "This must be a time in ISO 8601."))
}

fn milliseconds(time: TimeDelta) -> f64 {
    time.num_microseconds().unwrap_or_default() as f64 / 1000.0
}

enum Anchor {
    Trace(String),
    Log(uuid::Uuid, DateTime<Utc>),
    Attribute(String, String, DateTime<Utc>),
}

impl Anchor {
    fn new(anchor: &Value) -> Result<Self, ApiError> {
        let text = |name: &str| anchor[name].as_str().filter(|text| !text.is_empty());
        let attribute = &anchor["attribute"];
        match (text("traceId"), text("logUuid"), attribute.is_object()) {
            (Some(id), None, false) => {
                let id = hex(id);
                let is_id = id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit());
                match is_id {
                    true => Ok(Self::Trace(id)),
                    false => Err(ApiError::invalid("traceId", "Use the 32 hex digits.")),
                }
            }
            (None, Some(id), false) => {
                let id = uuid::Uuid::parse_str(id);
                let id = id.map_err(|_| ApiError::invalid("logUuid", "This is not an id."))?;
                Ok(Self::Log(id, time_of(&anchor["timestamp"], "timestamp")?))
            }
            (None, None, true) => {
                let text = |name: &str| {
                    let value = attribute[name].as_str().filter(|text| !text.is_empty());
                    let value = value.map(str::to_owned);
                    value.ok_or_else(|| ApiError::invalid(name, "This field is required."))
                };
                let around = time_of(&anchor["around"], "around")?;
                Ok(Self::Attribute(text("key")?, text("value")?, around))
            }
            _ => Err(ApiError::invalid(
                "anchor",
                "Give exactly one of traceId, logUuid and attribute.",
            )),
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Trace(_) => "trace",
            Self::Log(..) => "log",
            Self::Attribute(..) => "attribute",
        }
    }
}

#[derive(Deserialize)]
struct Line {
    timestamp: DateTime<Utc>,
    service: String,
    severity: String,
    body: String,
    attributes: BTreeMap<String, String>,
    uuid: String,
    trace_id: String,
}

/// Long values are left out: they would make the answer large, and nobody follows them.
fn line_columns() -> String {
    format!(
        "timestamp, toString(service_name) AS service, toString(severity_text) AS severity, \
         substringUTF8(body, 1, {BODY}) AS body, \
         mapFilter((name, value) -> length(value) BETWEEN 1 AND 200, attributes) AS attributes, \
         toString(uuid) AS uuid, trace_id"
    )
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Bounds {
    count: u64,
    first: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
    services: Vec<String>,
}

async fn bounds(context: &Context, filter: Filter) -> Result<Bounds, ApiError> {
    let sql = format!(
        "SELECT count() AS count, min(timestamp) AS first, max(timestamp) AS last, \
         arraySort(groupUniqArray(100)(toString(service_name))) AS services \
         FROM logs WHERE {}",
        filter.sql()
    );
    let found: Vec<Bounds> = rows(context, sql, filter.params).await?;
    Ok(found.into_iter().next().unwrap_or_default())
}

#[derive(Deserialize)]
struct Span {
    timestamp: DateTime<Utc>,
    span_id: String,
    is_root_span: bool,
    name: String,
    service: String,
    duration_nano: u64,
    is_error: bool,
    /// Of its own children, as far as they were read.
    #[serde(default)]
    self_time: i64,
}

impl Span {
    fn end(&self) -> DateTime<Utc> {
        let long = i64::try_from(self.duration_nano).unwrap_or(i64::MAX);
        let end = self
            .timestamp
            .checked_add_signed(TimeDelta::nanoseconds(long));
        end.unwrap_or(self.timestamp)
    }

    fn show(&self, start: DateTime<Utc>) -> Value {
        json!({
            "span_id": self.span_id,
            "name": self.name,
            "service": self.service,
            "start_offset_ms": milliseconds(self.timestamp - start),
            "duration_ms": self.duration_nano as f64 / 1e6,
            "self_time_ms": self.self_time as f64 / 1e6,
            "status": if self.is_error { "error" } else { "ok" },
        })
    }
}

/// The first spans of a trace, and whether there are more.
async fn spans(context: &Context, team: &Team, trace: &str) -> Result<(Vec<Span>, bool), ApiError> {
    let mut filter = Filter::team(team.id);
    let id = filter.params.text(trace);
    filter.push(format!("trace_id = {id} AND expires_at > now()"));
    let sql = format!(
        "SELECT timestamp, span_id, parent_span_id, is_root_span, \
         substringUTF8(name, 1, {BODY}) AS name, toString(service_name) AS service, \
         duration_nano, status_code = 2 AS is_wrong FROM trace_spans WHERE {} \
         ORDER BY timestamp, span_id LIMIT {}",
        filter.sql(),
        SPANS + 1
    );
    let mut found: Vec<Value> = rows(context, sql, filter.params).await?;
    let has_more = found.len() > SPANS;
    found.truncate(SPANS);
    traces::self_times(&mut found);
    let spans = found.into_iter().map(|mut span| {
        span["is_error"] = (span["is_wrong"] == 1).into();
        span["self_time"] = span["self_time_nano"].as_i64().unwrap_or_default().into();
        serde_json::from_value(span).map_err(ApiError::internal)
    });
    Ok((spans.collect::<Result<_, _>>()?, has_more))
}

fn sum_up(spans: &[Span], is_truncated: bool, start: DateTime<Utc>) -> Value {
    let mut services: Vec<_> = spans.iter().map(|span| span.service.as_str()).collect();
    services.sort_unstable();
    services.dedup();
    let mut slowest: Vec<_> = spans.iter().collect();
    slowest.sort_by_key(|span| std::cmp::Reverse(span.duration_nano));
    let slowest = slowest.into_iter().take(5).map(|span| span.show(start));
    let wrong = spans.iter().filter(|span| span.is_error).take(10);
    let wrong = wrong.map(|span| span.show(start));
    let root = spans.iter().find(|span| span.is_root_span);
    json!({
        "span_count": spans.len(),
        "truncated": is_truncated,
        "services": services,
        "root": root.map(|span| span.show(start)),
        "error_spans": wrong.collect::<Vec<_>>(),
        "slowest": slowest.collect::<Vec<_>>(),
    })
}

/// Names that say that the value belongs to one thing, such as `order_id` or `requestId`.
fn is_id(name: &str) -> bool {
    let last = name.rsplit(['.', '_', '-']).next().unwrap_or_default();
    ["id", "uuid", "key"].contains(&last.to_ascii_lowercase().as_str()) || last.ends_with("Id")
}

/// Attributes that the log at the start does not have in the same way.
fn different(line: &Line, start: Option<&Line>) -> String {
    let same = |name: &str, value: &String| {
        start.is_some_and(|start| start.attributes.get(name) == Some(value))
    };
    let mut out = String::new();
    for (name, value) in &line.attributes {
        if !same(name, value) && out.len() < BODY {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(name);
            out.push('=');
            out.push_str(value);
        }
    }
    out
}

/// The logs around one log, one trace or one value of an attribute, the earliest first.
/// `query.anchor` has one of `traceId`, `logUuid` with `timestamp`, and `attribute` with
/// `around`. `include: ["spans"]` sums up the spans of the trace.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/context",
    operation_id = "getLogsContext", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn context(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(path): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &path, LOGS).await?;
    let query = search(sent)?;
    let limit = limit(&query, 100, 500)? as usize;
    let anchor = Anchor::new(&query["anchor"])?;
    let wants_spans = strings(&query["include"], "include")?.contains(&"spans".to_owned());
    // A key can be for logs alone.
    let sees_spans = match open(&context, &headers, &path, TRACING).await {
        Ok(_) => true,
        Err(error) if wants_spans => return Err(error),
        Err(_) => false,
    };
    let usual = match anchor {
        Anchor::Trace(_) => TimeDelta::seconds(30),
        _ => TimeDelta::minutes(5),
    };
    let pad = match query["padding"].as_str() {
        None => usual,
        Some(text) => padding(text)
            .ok_or_else(|| ApiError::invalid("padding", "Use 30s, 5m or 1h, up to 6h."))?,
    };
    let mut services = strings(&query["serviceNames"], "serviceNames")?;
    let is_chosen = !services.is_empty();
    let mut all = Filter::team(team.id);
    all.push("expires_at > now()".into());
    let mut notes = vec![];
    let mut own: Option<Line> = None;
    let mut only = None;
    let mut summary = Value::Null;
    // The time that others are measured from, and the first and last of what was asked for.
    let (at, start, end, trace) = match &anchor {
        Anchor::Trace(id) => {
            let (spans, has_more) = match sees_spans {
                true => spans(&context, &team, id).await?,
                false => (vec![], false),
            };
            let mut filter = all.clone();
            let trace = filter.params.text(id);
            filter.push(format!("trace_id = {trace}"));
            let logs = bounds(&context, filter).await?;
            let first = spans.first().map(|span| span.timestamp);
            let last = spans.iter().map(Span::end).max();
            let (first, last) = match (first, last) {
                (Some(first), Some(last)) => (first, last),
                _ if logs.count > 0 => {
                    notes.push("The trace has no spans here. Its time is that of its logs.");
                    let first = logs.first.unwrap_or_default();
                    (first, logs.last.unwrap_or(first))
                }
                _ => return Err(ApiError::NotFound),
            };
            if !is_chosen {
                services = spans.iter().map(|span| span.service.clone()).collect();
                services.extend(logs.services);
                services.sort_unstable();
                services.dedup();
            }
            if wants_spans {
                summary = sum_up(&spans, has_more, first);
            }
            // Programs send any length of a span.
            let last = last.min(first + TimeDelta::hours(HOURS));
            (first, Some(first), Some(last), Some(id.clone()))
        }
        Anchor::Log(id, time) => {
            let mut filter = all.clone();
            let id = filter.params.uuid(*id);
            filter.push(format!("uuid = {id}"));
            let near = TimeDelta::seconds(1);
            filter.time(Range {
                from: *time - near,
                to: *time + near,
            });
            let columns = line_columns();
            let sql = format!("SELECT {columns} FROM logs WHERE {} LIMIT 1", filter.sql());
            let found: Vec<Line> = rows(&context, sql, filter.params).await?;
            let line = found.into_iter().next().ok_or(ApiError::NotFound)?;
            if !is_chosen {
                services = vec![line.service.clone()];
            }
            let trace = Some(line.trace_id.clone());
            let trace = trace.filter(|id| id.bytes().any(|byte| byte != b'0'));
            let time = line.timestamp;
            own = Some(line);
            (time, Some(time), Some(time), trace)
        }
        Anchor::Attribute(key, value, around) => {
            let (key, value) = (all.params.text(key), all.params.text(value));
            let condition =
                format!("(attributes[{key}] = {value} OR resource_attributes[{key}] = {value})");
            let mut filter = all.clone();
            filter.push(condition.clone());
            filter.time(Range {
                from: *around - pad,
                to: *around + pad,
            });
            let found = bounds(&context, filter).await?;
            if !is_chosen {
                services = found.services;
            }
            only = Some(condition);
            let is_there = found.count > 0;
            let (first, last) = (found.first, found.last);
            (
                *around,
                first.filter(|_| is_there),
                last.filter(|_| is_there),
                None,
            )
        }
    };
    let window = match &anchor {
        Anchor::Attribute(..) => Range {
            from: at - pad,
            to: at + pad,
        },
        _ => Range {
            from: start.unwrap_or(at) - pad,
            to: end.unwrap_or(at) + pad,
        },
    };

    let keys = match &own {
        Some(line) => correlation(&context, all.clone(), line, window).await?,
        None => vec![],
    };
    let mut filter = all;
    filter.parts.extend(only);
    let levels = strings(&query["severityLevels"], "severityLevels")?;
    for (column, values) in [
        ("service_name", services.clone()),
        ("severity_text", levels),
    ] {
        if !values.is_empty() {
            let values = filter.params.list(values);
            filter.push(format!("has({values}, toString({column}))"));
        }
    }
    filter.time(window);
    if let Some(cursor) = query["after"].as_str() {
        let (time, id) = read_cursor(cursor, "uuid")?;
        let id = uuid::Uuid::parse_str(&id);
        let id = id.map_err(|_| ApiError::invalid("after", "Invalid cursor format"))?;
        let (time, id) = (filter.params.time(time), filter.params.uuid(id));
        filter.push(format!("(timestamp, uuid) > ({time}, {id})"));
    }
    let sql = format!(
        "SELECT {} FROM logs WHERE {} ORDER BY logs.timestamp, logs.uuid LIMIT {}",
        line_columns(),
        filter.sql(),
        limit + 1
    );
    let mut lines: Vec<Line> = rows(&context, sql, filter.params).await?;
    let is_truncated = lines.len() > limit;
    lines.truncate(limit);
    let cursor = lines.last().filter(|_| is_truncated).map(|line| {
        // All digits, or logs of the same millisecond would come twice.
        let time = line
            .timestamp
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
        write_cursor(&time.into(), "uuid", &line.uuid.clone().into())
    });
    let timeline = lines.iter().map(|line| {
        json!({
            "t_offset_ms": milliseconds(line.timestamp - at),
            "timestamp": line.timestamp.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            "service": line.service,
            "severity": line.severity,
            "body": line.body,
            "attrs": different(line, own.as_ref()),
            "uuid": line.uuid,
        })
    });
    let timeline: Vec<_> = timeline.collect();

    let mut next = vec![];
    let mut call = |why: &str, query: Value| {
        next.push(json!({"tool": "logs-context", "why": why, "query": query}));
    };
    if let Some(cursor) = &cursor {
        let mut page = query.clone();
        page["after"] = cursor.as_str().into();
        call("The next page of the timeline", page);
    }
    if let (Anchor::Log(..), Some(trace)) = (&anchor, &trace) {
        let include = if sees_spans {
            json!(["spans"])
        } else {
            json!([])
        };
        let query = json!({"anchor": {"traceId": trace}, "include": include});
        call("The whole trace of this log", query);
    }
    if let Some(one) = keys.iter().find(|one| one["log_count"].as_u64() > Some(1)) {
        let query = json!({"anchor": {"attribute": {"key": one["key"], "value": one["value"]},
            "around": text_of(at)}});
        call("All logs with the same id", query);
    }
    let duration = start.zip(end).map(|(start, end)| milliseconds(end - start));
    Ok(Json(json!({
        "window": {
            "current": {"from": text_of(window.from), "to": text_of(window.to)},
            "timezone": "UTC",
        },
        "anchor": {
            "type": anchor.kind(),
            "trace_id": trace,
            "timestamp": text_of(at),
            "start": start.map(text_of),
            "end": end.map(text_of),
            "duration_ms": duration,
            "services": services,
        },
        "correlation_keys": keys,
        "timeline": timeline,
        "spans_summary": summary,
        "truncated": is_truncated,
        "next_cursor": cursor,
        "next": next,
        "notes": notes,
    })))
}

/// The ids in a log, and how many logs of any service have them as well.
async fn correlation(
    context: &Context,
    mut filter: Filter,
    line: &Line,
    window: Range,
) -> Result<Vec<Value>, ApiError> {
    const KEYS: usize = 10;
    let ids = line.attributes.iter().filter(|(name, _)| is_id(name));
    let ids: Vec<_> = ids.take(KEYS).collect();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    filter.time(window);
    let mut counts = vec![];
    for (name, value) in &ids {
        let (name, value) = (
            filter.params.text(name.as_str()),
            filter.params.text(value.as_str()),
        );
        counts.push(format!("countIf(attributes[{name}] = {value})"));
    }
    let sql = format!(
        "SELECT [{}] AS counts FROM logs WHERE {}",
        counts.join(", "),
        filter.sql()
    );
    let found: Vec<Value> = rows(context, sql, filter.params).await?;
    let shown = ids.iter().enumerate().map(|(index, (name, value))| {
        let count = found.first().map(|row| row["counts"][index].clone());
        json!({"key": name, "value": value, "log_count": count})
    });
    Ok(shown.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_one_anchor() {
        let trace = "0af7651916cd43dd8448eb211c80319c";
        let id = "0190b0d0-0000-7000-8000-000000000001";
        let time = "2026-01-01T00:00:00Z";
        for (anchor, kind) in [
            (json!({"traceId": trace}), "trace"),
            (json!({"logUuid": id, "timestamp": time}), "log"),
            (
                json!({"attribute": {"key": "a", "value": "b"}, "around": time}),
                "attribute",
            ),
        ] {
            assert_eq!(Anchor::new(&anchor).map(|one| one.kind()).ok(), Some(kind));
        }
        for wrong in [
            json!({}),
            json!({"traceId": "../x"}),
            json!({"traceId": trace, "logUuid": id, "timestamp": time}),
            json!({"logUuid": id}),
            json!({"logUuid": id, "timestamp": "9999-01-01T00:00:00Z"}),
            json!({"attribute": {"key": "a", "value": "b"}}),
            json!({"attribute": {"key": "a"}, "around": time}),
        ] {
            assert!(Anchor::new(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn reads_the_time_around() {
        assert_eq!(padding("30s"), Some(TimeDelta::seconds(30)));
        assert_eq!(padding("6h"), Some(TimeDelta::hours(6)));
        for wrong in ["", "7h", "s", "-5m", "5", "5é"] {
            assert_eq!(padding(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn knows_ids() {
        for name in [
            "id",
            "order_id",
            "requestId",
            "http.request.id",
            "idempotency-key",
        ] {
            assert!(is_id(name), "{name}");
        }
        for name in ["paid", "status", "user_agent", "keyboard"] {
            assert!(!is_id(name), "{name}");
        }
    }
}
