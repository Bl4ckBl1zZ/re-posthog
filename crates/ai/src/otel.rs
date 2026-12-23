//! OpenTelemetry traces of AI libraries, at the paths of PostHog. Each AI span becomes one
//! `$ai_…` event in the log. Other spans of a request are ignored.

use std::sync::Arc;

use app_capture::{UploadError, UploadLimits, Uploads};
use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::log::{LogError, Stream};
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use utoipa_axum::router::OpenApiRouter;
use uuid::Uuid;

use crate::{json_bytes, json_values, parse_text};

/// Of the body as it was sent.
const SENT_BYTES: usize = 4 * 1024 * 1024;
const DECODED_BYTES: usize = 25 * 1024 * 1024;
/// Memory for all requests together.
const IN_FLIGHT: usize = 192 * 1024 * 1024;
const LIMITS: UploadLimits = UploadLimits {
    sent: SENT_BYTES,
    decoded: DECODED_BYTES,
    copies: 4,
    parsed: parsed_bytes,
};
/// Of attributes and what is in them, and as many again in the JSON of texts. Each takes about 100 bytes, and can be sent in 2.
const MAX_VALUES: usize = 300_000;
/// What the largest body leaves of the memory that a request may use.
const MOST_PARSED: usize = 128 * 1024 * 1024;

/// Memory for the values of a body, besides the copies of its text. Those with too many are
/// refused before they are read.
fn parsed_bytes(body: &[u8]) -> usize {
    let is_json = body.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{');
    let bytes = match is_json {
        true if json_values(body) > MAX_VALUES => 0,
        true => json_bytes(body),
        false => match proto_values(body, Message::Export) {
            Ok(values) if values <= MAX_VALUES => values * 200,
            _ => 0,
        },
    };
    let most = MOST_PARSED.saturating_sub(LIMITS.copies * body.len());
    bytes.saturating_sub(2 * body.len()).min(most)
}
const MAX_SPANS: usize = 1000;
const MAX_AI_SPANS: usize = 100;

pub fn routes() -> OpenApiRouter<Context> {
    let uploads = Arc::new(Uploads::new(app_capture::Settings::part(IN_FLIGHT)));
    let mut router = OpenApiRouter::new();
    for path in ["/i/v0/ai/otel", "/i/v0/ai/otel/", "/i/v0/ai/otel/v1/traces"] {
        let uploads = Arc::clone(&uploads);
        let handle = move |State(context): State<Context>, request: Request| async move {
            receive(&context, &uploads, request).await
        };
        router = router.route(path, post(handle));
    }
    router
}

/// The parts of the OTLP messages that are used here.
mod proto {
    use prost::{Message, Oneof};

    #[derive(Clone, PartialEq, Message)]
    pub struct Export {
        #[prost(message, repeated, tag = "1")]
        pub resource_spans: Vec<ResourceSpans>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct ResourceSpans {
        #[prost(message, optional, tag = "1")]
        pub resource: Option<Resource>,
        #[prost(message, repeated, tag = "2")]
        pub scope_spans: Vec<ScopeSpans>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct Resource {
        #[prost(message, repeated, tag = "1")]
        pub attributes: Vec<KeyValue>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct ScopeSpans {
        #[prost(message, repeated, tag = "2")]
        pub spans: Vec<Span>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct Span {
        #[prost(bytes = "vec", tag = "1")]
        pub trace_id: Vec<u8>,
        #[prost(bytes = "vec", tag = "2")]
        pub span_id: Vec<u8>,
        #[prost(bytes = "vec", tag = "4")]
        pub parent_span_id: Vec<u8>,
        #[prost(string, tag = "5")]
        pub name: String,
        #[prost(fixed64, tag = "7")]
        pub start: u64,
        #[prost(fixed64, tag = "8")]
        pub end: u64,
        #[prost(message, repeated, tag = "9")]
        pub attributes: Vec<KeyValue>,
        #[prost(message, repeated, tag = "11")]
        pub events: Vec<Event>,
        #[prost(message, optional, tag = "15")]
        pub status: Option<Status>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct Event {
        #[prost(string, tag = "2")]
        pub name: String,
        #[prost(message, repeated, tag = "3")]
        pub attributes: Vec<KeyValue>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct Status {
        #[prost(string, tag = "2")]
        pub message: String,
        #[prost(int32, tag = "3")]
        pub code: i32,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct KeyValue {
        #[prost(string, tag = "1")]
        pub key: String,
        #[prost(message, optional, tag = "2")]
        pub value: Option<AnyValue>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct AnyValue {
        #[prost(oneof = "Any", tags = "1, 2, 3, 4, 5, 6, 7")]
        pub value: Option<Any>,
    }
    #[derive(Clone, PartialEq, Oneof)]
    pub enum Any {
        #[prost(string, tag = "1")]
        Text(String),
        #[prost(bool, tag = "2")]
        Bool(bool),
        #[prost(int64, tag = "3")]
        Int(i64),
        #[prost(double, tag = "4")]
        Double(f64),
        #[prost(message, tag = "5")]
        Array(List),
        #[prost(message, tag = "6")]
        Object(Pairs),
        #[prost(bytes, tag = "7")]
        Bytes(Vec<u8>),
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct List {
        #[prost(message, repeated, tag = "1")]
        pub values: Vec<AnyValue>,
    }
    #[derive(Clone, PartialEq, Message)]
    pub struct Pairs {
        #[prost(message, repeated, tag = "1")]
        pub values: Vec<KeyValue>,
    }
}

type Attributes = Map<String, Value>;

/// A span, from either encoding.
#[derive(Debug, Default)]
struct Span {
    trace_id: String,
    span_id: String,
    parent_id: String,
    name: String,
    start: u64,
    end: u64,
    attributes: Attributes,
    /// Of the last event that is an exception.
    exception: Attributes,
    is_error: bool,
    status: String,
}

struct Refused(StatusCode, String);

fn bad(text: impl Into<String>) -> Refused {
    Refused(StatusCode::BAD_REQUEST, text.into())
}

fn too_large(text: impl Into<String>) -> Refused {
    Refused(StatusCode::PAYLOAD_TOO_LARGE, text.into())
}

fn busy() -> Refused {
    Refused(StatusCode::SERVICE_UNAVAILABLE, "try again later".into())
}

async fn receive(context: &Context, uploads: &Uploads, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let is_json = head
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    let stored = store(context, uploads, &head.headers, body, is_json).await;
    if let Err(Refused(status, text)) = &stored
        && matches!(
            *status,
            StatusCode::BAD_REQUEST | StatusCode::PAYLOAD_TOO_LARGE
        )
        && let Some(token) = token(&head.headers)
    {
        let notice = CapturedEvent::refused(token, Utc::now(), "ai_request_refused", "", text);
        if let Ok(record) = notice.encode()
            && let Err(error) = context.log.append(Stream::Events, vec![record]).await
        {
            tracing::error!(%error, "the log did not take a notice");
        }
    }
    match stored {
        // An answer without fields: all spans were taken.
        Ok(()) if is_json => axum::Json(json!({})).into_response(),
        Ok(()) => ([(header::CONTENT_TYPE, "application/x-protobuf")], "").into_response(),
        Err(Refused(status, detail)) => {
            let mut response = (status, axum::Json(json!({"error": detail}))).into_response();
            if status == StatusCode::SERVICE_UNAVAILABLE {
                let wait = header::HeaderValue::from_static("30");
                response.headers_mut().insert(header::RETRY_AFTER, wait);
            }
            response
        }
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let token = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = token.strip_prefix("Bearer ")?.trim();
    (!token.is_empty() && token.len() <= 64 && !token.starts_with("phx_")).then_some(token)
}

async fn store(
    context: &Context,
    uploads: &Uploads,
    headers: &HeaderMap,
    body: Body,
    is_json: bool,
) -> Result<(), Refused> {
    let token = token(headers).ok_or_else(|| {
        let text = "send the project token as Authorization: Bearer <token>";
        Refused(StatusCode::UNAUTHORIZED, text.into())
    })?;
    let now = Utc::now();
    let token = token.to_owned();
    let work = move |body: &[u8]| records(&token, body, is_json, now);
    let read = uploads.read(headers, None, body, LIMITS, work).await;
    let (records, _memory) = read.map_err(|error| match error {
        UploadError::TooLarge(limit) => too_large(format!("the body is over {limit} bytes")),
        UploadError::Busy => busy(),
        UploadError::Broken(why) => bad(why),
    })?;
    let records = records?;
    if records.is_empty() {
        return Ok(());
    }
    let appended = context.log.append(Stream::Events, records).await;
    appended.map(|_| ()).map_err(|error| {
        if let LogError::TooLarge { max, .. } = error {
            return too_large(format!("a span is over {max} bytes"));
        }
        tracing::error!(%error, "the log did not take AI spans");
        busy()
    })
}

fn records(
    token: &str,
    body: &[u8],
    is_json: bool,
    now: DateTime<Utc>,
) -> Result<Vec<Bytes>, Refused> {
    // Before they are read: small values take many times the memory of their text.
    let values = if is_json {
        json_values(body)
    } else {
        proto_values(body, Message::Export).map_err(|error| bad(error.to_string()))?
    };
    if values > MAX_VALUES {
        return Err(too_large(format!(
            "over {MAX_VALUES} values in one request"
        )));
    }
    let spans = if is_json {
        from_json(body)?
    } else {
        from_proto(body)?
    };
    let mut bytes = 0;
    let mut left = MAX_VALUES;
    let mut records = vec![];
    for (resource, span) in spans {
        let Some(event) = event(token, &resource, span, now, &mut left) else {
            continue;
        };
        if records.len() == MAX_AI_SPANS {
            return Err(bad(format!("over {MAX_AI_SPANS} AI spans in one request")));
        }
        let record = event.encode();
        let record = record.map_err(|_| bad("a span cannot be stored"))?;
        // Each repeats what its resource says.
        bytes += record.len();
        if bytes > DECODED_BYTES {
            let text = format!("the events of one request are over {DECODED_BYTES} bytes");
            return Err(too_large(text));
        }
        records.push(record);
    }
    Ok(records)
}

/// The messages of `proto` that can be there many times, or have such.
#[derive(Clone, Copy)]
enum Message {
    Export,
    ResourceSpans,
    Resource,
    ScopeSpans,
    Span,
    Event,
    KeyValue,
    AnyValue,
    List,
    Pairs,
}

/// How many messages there are, without making them.
fn proto_values(mut body: &[u8], message: Message) -> Result<usize, prost::DecodeError> {
    // Those of Prost take 100 levels, and three calls for each level of a value.
    fn walk(body: &mut &[u8], message: Message, depth: usize) -> Result<usize, prost::DecodeError> {
        use prost::encoding::{DecodeContext, WireType, decode_key, decode_varint, skip_field};

        let mut count = 1;
        while !body.is_empty() {
            let (tag, kind) = decode_key(body)?;
            let inner = match (message, tag) {
                (Message::Export, 1) => Message::ResourceSpans,
                (Message::ResourceSpans, 1) => Message::Resource,
                (Message::ResourceSpans, 2) => Message::ScopeSpans,
                (Message::ScopeSpans, 2) => Message::Span,
                (Message::Span, 11) => Message::Event,
                (Message::Resource | Message::Pairs, 1)
                | (Message::Span, 9)
                | (Message::Event, 3) => Message::KeyValue,
                (Message::KeyValue, 2) | (Message::List, 1) => Message::AnyValue,
                (Message::AnyValue, 5) => Message::List,
                (Message::AnyValue, 6) => Message::Pairs,
                _ => {
                    skip_field(kind, tag, body, DecodeContext::default())?;
                    continue;
                }
            };
            let size = match kind {
                WireType::LengthDelimited => usize::try_from(decode_varint(body)?).ok(),
                _ => None,
            };
            let part = size.and_then(|size| body.split_at_checked(size));
            let Some((mut part, rest)) = part.filter(|_| depth < 200) else {
                // Not valid, which `decode` explains.
                return Ok(count);
            };
            count += walk(&mut part, inner, depth + 1)?;
            *body = rest;
        }
        Ok(count)
    }
    walk(&mut body, message, 0)
}

/// What all spans of a resource say, once for all of them.
type Shared = Arc<Attributes>;

fn from_proto(body: &[u8]) -> Result<Vec<(Shared, Span)>, Refused> {
    use prost::Message as _;

    let export = proto::Export::decode(body).map_err(|error| bad(error.to_string()))?;
    let mut spans = vec![];
    for group in export.resource_spans {
        let resource = Arc::new(pairs(group.resource.map(|resource| resource.attributes)));
        for span in group.scope_spans.into_iter().flat_map(|scope| scope.spans) {
            count(spans.len())?;
            let mut events = span.events.into_iter().rev();
            let exception = events.find(|event| {
                let tells = |pair: &proto::KeyValue| pair.key.starts_with("exception.");
                event.name == "exception" || event.attributes.iter().any(tells)
            });
            let status = span.status.unwrap_or_default();
            spans.push((
                Arc::clone(&resource),
                Span {
                    trace_id: hex(&span.trace_id),
                    span_id: hex(&span.span_id),
                    parent_id: hex(&span.parent_span_id),
                    name: span.name,
                    start: span.start,
                    end: span.end,
                    attributes: pairs(Some(span.attributes)),
                    exception: pairs(exception.map(|event| event.attributes)),
                    is_error: status.code == 2,
                    status: status.message,
                },
            ));
        }
    }
    Ok(spans)
}

fn count(spans: usize) -> Result<(), Refused> {
    match spans < MAX_SPANS {
        true => Ok(()),
        false => Err(bad(format!("over {MAX_SPANS} spans in one request"))),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn pairs(pairs: Option<Vec<proto::KeyValue>>) -> Attributes {
    let pairs = pairs.unwrap_or_default().into_iter();
    pairs
        .filter_map(|pair| Some((pair.key, value(pair.value?.value?))))
        .collect()
}

/// Prost limits the depth to 100.
fn value(any: proto::Any) -> Value {
    match any {
        proto::Any::Text(text) => text.into(),
        proto::Any::Bool(value) => value.into(),
        proto::Any::Int(value) => value.into(),
        proto::Any::Double(value) => value.into(),
        proto::Any::Bytes(bytes) => hex(&bytes).into(),
        proto::Any::Object(object) => pairs(Some(object.values)).into(),
        proto::Any::Array(list) => {
            let values = list.values.into_iter().filter_map(|item| item.value);
            values.map(value).collect()
        }
    }
}

/// The JSON encoding: ids are hexadecimal, 64-bit numbers are text.
fn from_json(body: &[u8]) -> Result<Vec<(Shared, Span)>, Refused> {
    fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
        value[key].as_array().map(Vec::as_slice).unwrap_or_default()
    }

    let export: Value = serde_json::from_slice(body).map_err(|error| bad(error.to_string()))?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let nanos = |value: &Value| {
        let number = value.as_str().and_then(|text| text.parse().ok());
        number.or_else(|| value.as_u64()).unwrap_or(0)
    };
    let mut spans = vec![];
    for group in list(&export, "resourceSpans") {
        let resource = Arc::new(json_pairs(&group["resource"]["attributes"]));
        for scope in list(group, "scopeSpans") {
            for span in list(scope, "spans") {
                count(spans.len())?;
                let events = list(span, "events");
                let exceptions = events.iter().rev().map(|event| {
                    let attributes = json_pairs(&event["attributes"]);
                    let tells = attributes.keys().any(|key| key.starts_with("exception."));
                    (event["name"] == "exception" || tells, attributes)
                });
                let mut exceptions = exceptions.filter(|(is_exception, _)| *is_exception);
                let code = &span["status"]["code"];
                spans.push((
                    Arc::clone(&resource),
                    Span {
                        trace_id: text(&span["traceId"]).to_lowercase(),
                        span_id: text(&span["spanId"]).to_lowercase(),
                        parent_id: text(&span["parentSpanId"]).to_lowercase(),
                        name: text(&span["name"]),
                        start: nanos(&span["startTimeUnixNano"]),
                        end: nanos(&span["endTimeUnixNano"]),
                        attributes: json_pairs(&span["attributes"]),
                        exception: exceptions
                            .next()
                            .map(|(_, found)| found)
                            .unwrap_or_default(),
                        is_error: code == 2 || code == "STATUS_CODE_ERROR",
                        status: text(&span["status"]["message"]),
                    },
                ));
            }
        }
    }
    Ok(spans)
}

fn json_pairs(pairs: &Value) -> Attributes {
    let pairs = pairs.as_array().into_iter().flatten();
    pairs
        .filter_map(|pair| {
            Some((
                pair["key"].as_str()?.to_owned(),
                json_value(&pair["value"])?,
            ))
        })
        .collect()
}

fn json_value(any: &Value) -> Option<Value> {
    let (kind, value) = any.as_object()?.iter().next()?;
    Some(match kind.as_str() {
        "intValue" => match value.as_str().and_then(|text| text.parse::<i64>().ok()) {
            Some(number) => number.into(),
            None => value.clone(),
        },
        "arrayValue" => {
            let values = value["values"].as_array().into_iter().flatten();
            values.filter_map(json_value).collect()
        }
        "kvlistValue" => json_pairs(&value["values"]).into(),
        _ => value.clone(),
    })
}

/// Which library made it, by the names of its attributes.
fn event_name(attributes: &Attributes) -> Option<&'static str> {
    let has = |prefix: &str| attributes.keys().any(|key| key.starts_with(prefix));
    let text = |key: &str| attributes.get(key).and_then(Value::as_str);
    let by_operation = || match text("gen_ai.operation.name") {
        Some("chat" | "text_completion" | "generate_content") => "$ai_generation",
        Some("embeddings") => "$ai_embedding",
        _ => "$ai_span",
    };
    if has("ai.") {
        let Some(operation) = text("ai.operationId") else {
            return Some(by_operation());
        };
        return Some(match operation {
            "ai.embed.doEmbed" | "ai.embedMany.doEmbed" => "$ai_embedding",
            _ if operation.ends_with(".doGenerate") || operation.ends_with(".doStream") => {
                "$ai_generation"
            }
            _ => "$ai_span",
        });
    }
    if has("traceloop.") || has("llm.request.type") {
        return Some(match text("llm.request.type") {
            Some("chat" | "completion") => "$ai_generation",
            Some("embedding" | "embeddings") => "$ai_embedding",
            _ => by_operation(),
        });
    }
    (has("gen_ai.") || has("pydantic_ai.")).then(by_operation)
}

/// Pairs of an attribute and the property it becomes. The first one that is there wins.
const NAMES: [(&str, &str); 31] = [
    ("gen_ai.input.messages", "$ai_input"),
    ("ai.prompt.messages", "$ai_input"),
    ("ai.prompt", "$ai_input"),
    ("ai.values", "$ai_input"),
    ("ai.value", "$ai_input"),
    ("gen_ai.output.messages", "$ai_output_choices"),
    ("ai.response.text", "$ai_output_choices"),
    ("ai.response.toolCalls", "$ai_output_choices"),
    ("ai.response.object", "$ai_output_choices"),
    ("gen_ai.tool.definitions", "$ai_tools"),
    ("ai.prompt.tools", "$ai_tools"),
    ("gen_ai.usage.input_tokens", "$ai_input_tokens"),
    ("gen_ai.usage.prompt_tokens", "$ai_input_tokens"),
    ("ai.usage.promptTokens", "$ai_input_tokens"),
    ("ai.usage.tokens", "$ai_input_tokens"),
    ("gen_ai.usage.output_tokens", "$ai_output_tokens"),
    ("gen_ai.usage.completion_tokens", "$ai_output_tokens"),
    ("ai.usage.completionTokens", "$ai_output_tokens"),
    (
        "gen_ai.usage.cache_read.input_tokens",
        "$ai_cache_read_input_tokens",
    ),
    (
        "gen_ai.usage.cache_creation.input_tokens",
        "$ai_cache_creation_input_tokens",
    ),
    ("gen_ai.response.model", "$ai_model"),
    ("gen_ai.request.model", "$ai_model"),
    ("ai.response.model", "$ai_model"),
    ("ai.model.id", "$ai_model"),
    ("gen_ai.provider.name", "$ai_provider"),
    ("gen_ai.system", "$ai_provider"),
    ("ai.model.provider", "$ai_provider"),
    ("server.address", "$ai_base_url"),
    ("gen_ai.conversation.id", "$ai_session_id"),
    ("ai.telemetry.metadata.$ai_session_id", "$ai_session_id"),
    ("gen_ai.request.temperature", "$ai_temperature"),
];

/// Content that comes as JSON in a text.
const JSON: [&str; 3] = ["$ai_input", "$ai_output_choices", "$ai_tools"];

const DISTINCT_IDS: [&str; 4] = [
    "ai.telemetry.metadata.posthog_distinct_id",
    "ai.settings.context.posthog_distinct_id",
    "posthog.distinct_id",
    "user.id",
];

/// PostHog's namespace for people that a span does not name.
const NOBODY: Uuid = Uuid::from_u128(0x392e_81d5_3d13_4a6f_b541_bdbf_6c86_5e56);

/// `None` for a span that is not about AI.
fn event(
    token: &str,
    resource: &Attributes,
    mut span: Span,
    now: DateTime<Utc>,
    left: &mut usize,
) -> Option<CapturedEvent> {
    let mut name = event_name(&span.attributes)?;
    let noise = |key: &str| {
        let all = ["host.", "process.", "os.", "telemetry."];
        all.iter().any(|prefix| key.starts_with(prefix))
    };
    let kept = resource.iter().filter(|(key, _)| !noise(key));
    let mut properties: Attributes = kept.map(|(k, v)| (k.clone(), v.clone())).collect();
    properties.append(&mut span.attributes);

    let named = DISTINCT_IDS.iter().find_map(|key| {
        let id = properties.get(*key)?.as_str()?;
        (!id.is_empty()).then(|| id.to_owned())
    });
    let has = |prefix: &str| properties.keys().any(|key| key.starts_with(prefix));
    let is_anthropic = has("anthropic.");
    // As in PostHog, only the names of these libraries say what a span is called.
    let is_general = !is_anthropic && !has("pydantic_ai.") && !has("logfire.");
    if let Some(session) = properties.remove("anthropic.session.id")
        && session.as_str().is_some_and(|session| !session.is_empty())
    {
        // Wider than a conversation.
        let entry = properties.entry("$ai_session_id");
        entry.or_insert(session);
    }
    for (from, to) in NAMES {
        let Some(mut value) = properties.remove(from) else {
            continue;
        };
        if properties.contains_key(to) {
            continue;
        }
        if JSON.contains(&to)
            && let Some(parsed) = value.as_str().and_then(|text| parse_text(text, left))
        {
            value = parsed;
        }
        if to == "$ai_output_choices" && from.starts_with("ai.") {
            value = json!([{"role": "assistant", "content": value}]);
        }
        properties.insert(to.into(), value);
    }
    add_instructions(&mut properties, left);
    add_indexed(&mut properties, "gen_ai.prompt.", "$ai_input");
    add_indexed(&mut properties, "gen_ai.completion.", "$ai_output_choices");
    if is_anthropic {
        add_anthropic(&mut properties);
    }
    add_states(&mut properties, is_general, left);
    for key in [
        "gen_ai.operation.name",
        "llm.request.type",
        "user.id",
        "posthog.distinct_id",
    ] {
        properties.remove(key);
    }

    let mut set = |key: &str, value: Value| properties.insert(key.into(), value);
    set("$ai_trace_id", span.trace_id.clone().into());
    set("$ai_span_id", span.span_id.clone().into());
    if span.parent_id.trim_matches('0').is_empty() {
        if name == "$ai_span" {
            name = "$ai_trace";
        }
    } else {
        set("$ai_parent_id", span.parent_id.into());
    }
    set("$ai_ingestion_source", "otel".into());
    if !span.name.is_empty() {
        let entry = properties.entry("$ai_span_name");
        entry.or_insert(span.name.into());
    }
    let mut set = |key: &str, value: Value| properties.insert(key.into(), value);
    if span.end > span.start {
        set("$ai_latency", ((span.end - span.start) as f64 / 1e9).into());
    }
    // The address is that of a server, not of the person.
    let place = properties.remove("posthog.geoip_disable");
    let entry = properties.entry("$geoip_disable");
    entry.or_insert(place.unwrap_or(true.into()));
    if span.is_error {
        let text = error_text(&span.exception)
            .or_else(|| error_text(&properties).filter(|_| has_message(&properties)))
            .or_else(|| (!span.status.is_empty()).then_some(span.status))
            .or_else(|| error_text(&properties))
            .unwrap_or_else(|| "The span has an error without a message.".into());
        properties.insert("$ai_is_error".into(), true.into());
        properties.entry("$ai_error").or_insert(text.into());
        if let Some(status) = properties.get("http.response.status_code").cloned() {
            properties.entry("$ai_http_status").or_insert(status);
        }
    }

    let distinct_id = named.unwrap_or_else(|| {
        let from = match properties.get("$ai_session_id").and_then(Value::as_str) {
            Some(session) => format!("session:{session}"),
            None => format!("trace:{}", span.trace_id),
        };
        Uuid::new_v5(&NOBODY, from.as_bytes()).to_string()
    });
    let start = DateTime::from_timestamp_nanos(i64::try_from(span.start).unwrap_or(0));
    let is_usable = span.start > 0 && start < now + TimeDelta::hours(23);
    // The same for a span that is sent again, so it is stored once.
    let uuid = format!("{token}:{}:{}", span.trace_id, span.span_id);
    Some(CapturedEvent {
        token: token.into(),
        uuid: Uuid::new_v5(&NOBODY, uuid.as_bytes()),
        event: name.into(),
        distinct_id: distinct_id
            .replace('\0', "\u{fffd}")
            .chars()
            .take(200)
            .collect(),
        timestamp: if is_usable { start } else { now },
        received_at: now,
        sent_at: None,
        ip: None,
        historical_migration: false,
        skip_person_processing: false,
        properties: serde_json::value::to_raw_value(&properties).ok()?,
    })
}

/// Traceloop has an attribute for each part of a message: `gen_ai.prompt.0.role`.
fn add_indexed(properties: &mut Attributes, prefix: &str, to: &str) {
    type Numbered = std::collections::BTreeMap<usize, Attributes>;
    let mut messages = Numbered::new();
    // Of each message.
    let mut calls = std::collections::BTreeMap::<usize, Numbered>::new();
    let keys = properties.keys().filter(|key| key.starts_with(prefix));
    for key in keys.cloned().collect::<Vec<_>>() {
        let Some((index, field)) = key[prefix.len()..].split_once('.') else {
            continue;
        };
        let (Ok(index), Some(value)) = (index.parse(), properties.get(&key).cloned()) else {
            continue;
        };
        properties.remove(&key);
        let message = messages.entry(index).or_default();
        let call = field.strip_prefix("tool_calls.");
        let call = call.and_then(|rest| rest.split_once('.'));
        if let Some((number, part)) = call {
            let number = number.parse::<usize>().unwrap_or(0);
            let call = calls.entry(index).or_default().entry(number).or_default();
            match part {
                "name" | "arguments" => {
                    let function = call.entry("function").or_insert_with(|| json!({}));
                    // It can also have come as something else.
                    if let Some(function) = function.as_object_mut() {
                        function.insert(part.to_owned(), value);
                    }
                }
                _ => _ = call.insert(part.to_owned(), value),
            }
        } else {
            message.insert(field.to_owned(), value);
        }
    }
    for (index, calls) in calls {
        let calls = calls.into_values().map(|mut call| {
            call.entry("type").or_insert("function".into());
            call.entry("function").or_insert_with(|| json!({}));
            Value::Object(call)
        });
        let message = messages.entry(index).or_default();
        message.insert("tool_calls".into(), calls.collect());
    }
    if !messages.is_empty() && !properties.contains_key(to) {
        let messages = messages.into_values().map(Value::Object);
        properties.insert(to.into(), messages.collect());
    }
}

/// What went into a tool or an agent and what came out, and why a model stopped.
fn add_states(properties: &mut Attributes, is_general: bool, left: &mut usize) {
    for (from, to) in [
        ("ai.toolCall.args", "$ai_input_state"),
        ("gen_ai.tool.call.arguments", "$ai_input_state"),
        ("tool_arguments", "$ai_input_state"),
        ("traceloop.entity.input", "$ai_input_state"),
        ("ai.toolCall.result", "$ai_output_state"),
        ("gen_ai.tool.call.result", "$ai_output_state"),
        ("tool_response", "$ai_output_state"),
        ("final_result", "$ai_output_state"),
        ("traceloop.entity.output", "$ai_output_state"),
        ("ai.toolCall.name", "$ai_span_name"),
        ("gen_ai.tool.name", "$ai_span_name"),
        ("gen_ai.agent.name", "$ai_span_name"),
        ("traceloop.entity.name", "$ai_span_name"),
        ("ai.telemetry.functionId", "$ai_span_name"),
        ("ai.response.finishReason", "$ai_stop_reason"),
        ("llm.response.finish_reason", "$ai_stop_reason"),
        ("gen_ai.response.finish_reasons", "$ai_stop_reason"),
        (
            "ai.usage.outputTokenDetails.reasoningTokens",
            "$ai_reasoning_tokens",
        ),
    ] {
        let stays = is_general && from.starts_with("gen_ai.");
        if stays && to == "$ai_span_name" {
            continue;
        }
        let value = match stays {
            true => properties.get(from).cloned(),
            false => properties.remove(from),
        };
        let Some(mut value) = value else {
            continue;
        };
        if properties.contains_key(to) {
            continue;
        }
        if to.ends_with("_state")
            && let Some(parsed) = value.as_str().and_then(|text| parse_text(text, left))
        {
            value = parsed;
        }
        if let (true, Value::Array(reasons)) = (to == "$ai_stop_reason", &value) {
            value = reasons.first().cloned().unwrap_or_default();
        }
        properties.insert(to.into(), value);
    }
}

/// Spans that the SDKs of Anthropic send themselves. Other libraries can use the general
/// names here in another sense, so they mean this only in these spans.
fn add_anthropic(properties: &mut Attributes) {
    let number = |properties: &Attributes, key: &str| {
        let value = properties.get(key)?;
        let number = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
        number.is_finite().then_some(number)
    };
    // Whole numbers stay whole.
    #[expect(clippy::cast_possible_truncation, reason = "counts of tokens")]
    let count = |number: f64| match number.fract() {
        0.0 => Value::from(number as i64),
        _ => number.into(),
    };
    for (from, to) in [
        (
            "gen_ai.usage.cache_write.input_tokens",
            "$ai_cache_creation_input_tokens",
        ),
        (
            "gen_ai.usage.reasoning.output_tokens",
            "$ai_reasoning_tokens",
        ),
        ("gen_ai.request.max_tokens", "$ai_max_tokens"),
        ("gen_ai.request.stream", "$ai_stream"),
    ] {
        if let Some(value) = properties.remove(from) {
            properties.entry(to).or_insert(value);
        }
    }
    // What the cache holds is in the input here, so it must not be counted twice.
    if properties.contains_key("$ai_input_tokens") {
        let entry = properties.entry("$ai_cache_reporting_exclusive");
        entry.or_insert(false.into());
    }
    let ways = [
        (
            "anthropic.usage.cache_creation.ephemeral_5m_input_tokens",
            "$ai_cache_creation_5m_input_tokens",
        ),
        (
            "anthropic.usage.cache_creation.ephemeral_1h_input_tokens",
            "$ai_cache_creation_1h_input_tokens",
        ),
    ];
    let [short, long] = ways.map(|(from, _)| number(properties, from));
    if (short.is_some() || long.is_some())
        && !ways.iter().any(|(_, to)| properties.contains_key(*to))
    {
        let parts = [short.unwrap_or(0.0), long.unwrap_or(0.0)];
        let sum = parts[0] + parts[1];
        let total = "$ai_cache_creation_input_tokens";
        // The parts can be those of one of several calls.
        if number(properties, total).is_none_or(|total| (total - sum).abs() < 0.5) {
            properties.insert(total.into(), count(sum));
            for ((from, to), part) in ways.into_iter().zip(parts) {
                properties.remove(from);
                properties.insert(to.into(), count(part));
            }
        }
    }
    for (more, to) in [
        (
            "anthropic.usage.compaction.input_tokens",
            "$ai_input_tokens",
        ),
        (
            "anthropic.usage.compaction.output_tokens",
            "$ai_output_tokens",
        ),
    ] {
        if let (Some(more), Some(tokens)) = (number(properties, more), number(properties, to))
            && more > 0.0
        {
            properties.insert(to.into(), count(tokens + more));
        }
    }
    for from in [
        "anthropic.message.stop_reason",
        "anthropic.session.turn.stop_reason",
    ] {
        if let Some(Value::String(reason)) = properties.remove(from)
            && (1..=128).contains(&reason.len())
        {
            let entry = properties.entry("$ai_stop_reason");
            entry.or_insert(reason.into());
        }
    }
    if let Some(result) = properties.remove("anthropic.tool_result.content") {
        let entry = properties.entry("gen_ai.tool.call.result");
        entry.or_insert(result);
    }
    let searches = web_searches(properties.get("$ai_output_choices"));
    if searches > 0 {
        let entry = properties.entry("$ai_web_search_count");
        entry.or_insert(searches.into());
    }
    properties.insert("$ai_lib".into(), "opentelemetry/anthropic".into());
}

/// Searches that Anthropic made itself and that found something: these cost a fee.
fn web_searches(messages: Option<&Value>) -> usize {
    let messages = messages.and_then(Value::as_array).into_iter().flatten();
    let parts: Vec<_> = messages
        .flat_map(|message| message["parts"].as_array().into_iter().flatten())
        .collect();
    let ids = |is_it: &dyn Fn(&str, &Value) -> bool| {
        let parts = parts.iter().filter(|part| {
            let kind = part["type"].as_str().unwrap_or_default();
            is_it(kind, part)
        });
        let ids = parts.filter_map(|part| part["id"].as_str());
        ids.collect::<std::collections::BTreeSet<_>>()
    };
    let asked = ids(&|kind, part| {
        ["tool_call", "server_tool_call"].contains(&kind) && part["name"] == "web_search"
    });
    let answered = ids(&|kind, part| {
        ["tool_call_response", "server_tool_call_response"].contains(&kind)
            && part["response"].is_array()
    });
    let both = asked.intersection(&answered);
    both.filter(|id| id.starts_with("srvtoolu_")).count()
}

/// Some libraries send the system prompt apart from the messages.
fn add_instructions(properties: &mut Attributes, left: &mut usize) {
    let Some(value) = properties.remove("gen_ai.system_instructions") else {
        return;
    };
    let parsed = value.as_str().and_then(|text| parse_text(text, left));
    let text = match parsed.unwrap_or(value) {
        Value::String(text) => text,
        Value::Array(parts) => {
            let texts = parts.iter().filter_map(|part| part["content"].as_str());
            texts.collect::<Vec<_>>().join("\n\n")
        }
        other => other.to_string(),
    };
    let input = properties.entry("$ai_input").or_insert_with(|| json!([]));
    if let Value::Array(messages) = input
        && !text.is_empty()
        && messages
            .first()
            .is_none_or(|first| first["role"] != "system")
    {
        messages.insert(0, json!({"role": "system", "content": text}));
    }
}

/// The bare type of an error says less than the status of the span.
fn has_message(attributes: &Attributes) -> bool {
    let keys = ["exception.message", "error.message"];
    keys.iter()
        .any(|key| matches!(attributes.get(*key), Some(Value::String(text)) if !text.is_empty()))
}

fn error_text(attributes: &Attributes) -> Option<String> {
    let text = |key: &str| {
        attributes
            .get(key)?
            .as_str()
            .filter(|text| !text.is_empty())
    };
    ["exception", "error"].iter().find_map(|of| {
        let message = text(&format!("{of}.message"));
        match (text(&format!("{of}.type")), message) {
            (Some(kind), Some(message)) => Some(format!("{kind}: {message}")),
            (kind, message) => message.or(kind).map(str::to_owned),
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use app_core::event::read_properties;
    use app_core::log::Entry;
    use app_core::testing::context;
    use prost::Message as _;
    use tower::ServiceExt as _;

    use super::*;

    fn pair(key: &str, value: proto::Any) -> proto::KeyValue {
        proto::KeyValue {
            key: key.into(),
            value: Some(proto::AnyValue { value: Some(value) }),
        }
    }

    fn text(key: &str, value: &str) -> proto::KeyValue {
        pair(key, proto::Any::Text(value.into()))
    }

    fn span(id: u8, parent: Option<u8>, attributes: Vec<proto::KeyValue>) -> proto::Span {
        proto::Span {
            trace_id: vec![7; 16],
            span_id: vec![id; 8],
            parent_span_id: parent.map(|id| vec![id; 8]).unwrap_or_default(),
            name: format!("span {id}"),
            start: 1_760_000_000_000_000_000,
            end: 1_760_000_001_500_000_000,
            attributes,
            ..Default::default()
        }
    }

    fn export(spans: Vec<proto::Span>) -> Vec<u8> {
        let resource = proto::Resource {
            attributes: vec![text("service.name", "shop"), text("host.name", "secret")],
        };
        let scope_spans = vec![proto::ScopeSpans { spans }];
        let group = proto::ResourceSpans {
            resource: Some(resource),
            scope_spans,
        };
        let resource_spans = vec![group];
        proto::Export { resource_spans }.encode_to_vec()
    }

    async fn send(kind: &str, token: &str, body: Vec<u8>) -> (StatusCode, Vec<CapturedEvent>) {
        let context = context();
        let log = context.log.clone();
        let app = routes().split_for_parts().0.with_state(context);
        let request = Request::post("/i/v0/ai/otel/v1/traces")
            .header("content-type", kind)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body))
            .unwrap();
        let status = app.oneshot(request).await.unwrap().status();
        let batch = log.read(Stream::Events, 0, None, 1 << 30).await.unwrap();
        let events = batch.entries.into_iter().map(|entry| match entry {
            Entry::Record(record) => CapturedEvent::decode(&record.payload).unwrap(),
            Entry::Lost { .. } => panic!("lost"),
        });
        (status, events.collect())
    }

    #[tokio::test]
    async fn a_call_whose_function_is_a_text() {
        let attributes = vec![
            text("gen_ai.operation.name", "chat"),
            text("gen_ai.prompt.0.tool_calls.0.function", "odd"),
            text("gen_ai.prompt.0.tool_calls.0.name", "search"),
        ];
        let body = export(vec![span(1, None, attributes)]);
        let (status, events) = send("application/x-protobuf", "phc_a", body).await;
        assert_eq!((status, events.len()), (StatusCode::OK, 1));
    }

    #[tokio::test]
    async fn spans_become_events() {
        let mut failed = span(
            3,
            Some(1),
            vec![text("gen_ai.operation.name", "execute_tool")],
        );
        failed.status = Some(proto::Status {
            message: "boom".into(),
            code: 2,
        });
        failed.events = vec![proto::Event {
            name: "exception".into(),
            attributes: vec![
                text("exception.type", "Timeout"),
                text("exception.message", "slow"),
            ],
        }];
        let body = export(vec![
            span(1, None, vec![text("gen_ai.operation.name", "invoke_agent")]),
            span(
                2,
                Some(1),
                vec![
                    text("gen_ai.operation.name", "chat"),
                    text("gen_ai.request.model", "gpt-4o"),
                    text("gen_ai.response.model", "gpt-4o-mini"),
                    text("gen_ai.system", "openai"),
                    text(
                        "gen_ai.input.messages",
                        r#"[{"role":"user","content":"Hi"}]"#,
                    ),
                    text("gen_ai.system_instructions", "Be kind"),
                    text("user.id", "ann"),
                    pair("gen_ai.usage.input_tokens", proto::Any::Int(12)),
                ],
            ),
            failed,
            span(4, None, vec![text("http.method", "GET")]),
        ]);
        let (status, events) = send("application/x-protobuf", "phc_test_1", body).await;
        assert_eq!(status, 200);
        let names: Vec<_> = events.iter().map(|event| event.event.as_str()).collect();
        assert_eq!(names, ["$ai_trace", "$ai_generation", "$ai_span"]);
        let of =
            |n: usize| Value::Object(read_properties(&events[n].properties).into_iter().collect());
        let chat = of(1);
        assert_eq!(chat["$ai_model"], "gpt-4o-mini");
        assert_eq!(chat["$ai_provider"], "openai");
        assert_eq!(chat["$ai_input_tokens"], 12);
        assert_eq!(chat["$ai_input"][0]["content"], "Be kind");
        assert_eq!(chat["$ai_input"][1]["content"], "Hi");
        assert_eq!(chat["$ai_latency"], 1.5);
        assert_eq!(chat["$ai_parent_id"], "0101010101010101");
        assert_eq!(chat["service.name"], "shop");
        assert!(chat.get("host.name").is_none());
        assert_eq!(events[1].distinct_id, "ann");
        assert_eq!(events[0].timestamp.timestamp(), 1_760_000_000);
        assert_eq!(of(2)["$ai_error"], "Timeout: slow");
        // Without a name, all spans of a trace belong to one person.
        assert_eq!(events[0].distinct_id, events[2].distinct_id);
    }

    #[tokio::test]
    async fn the_sdk_of_anthropic() {
        let number = |key: &str, value: i64| pair(key, proto::Any::Int(value));
        let messages = json!([{"role": "assistant", "parts": [
            {"type": "server_tool_call", "id": "srvtoolu_1", "name": "web_search"},
            {"type": "server_tool_call", "id": "srvtoolu_2", "name": "web_search"},
            {"type": "tool_call", "id": "toolu_3", "name": "web_search"},
            {"type": "server_tool_call_response", "id": "srvtoolu_1", "response": []},
            {"type": "server_tool_call_response", "id": "srvtoolu_2", "response": {"error": 1}},
            {"type": "tool_call_response", "id": "toolu_3", "response": []}]}]);
        let attributes = vec![
            text("gen_ai.operation.name", "chat"),
            text("gen_ai.conversation.id", "thread"),
            text("anthropic.session.id", "session"),
            text("anthropic.message.stop_reason", "end_turn"),
            text("gen_ai.output.messages", &messages.to_string()),
            number("gen_ai.usage.input_tokens", 600),
            number("gen_ai.usage.cache_write.input_tokens", 300),
            number(
                "anthropic.usage.cache_creation.ephemeral_1h_input_tokens",
                300,
            ),
            number("anthropic.usage.compaction.input_tokens", 50),
        ];
        let body = export(vec![span(1, None, attributes)]);
        let (status, events) = send("application/x-protobuf", "phc_test", body).await;
        assert_eq!(status, StatusCode::OK);
        let properties: Value = serde_json::from_str(events[0].properties.get()).unwrap();
        for (name, expected) in [
            ("$ai_session_id", json!("session")),
            ("$ai_stop_reason", json!("end_turn")),
            ("$ai_input_tokens", json!(650)),
            ("$ai_cache_creation_input_tokens", json!(300)),
            ("$ai_cache_creation_5m_input_tokens", json!(0)),
            ("$ai_cache_creation_1h_input_tokens", json!(300)),
            ("$ai_cache_reporting_exclusive", json!(false)),
            ("$ai_web_search_count", json!(1)),
            ("$ai_lib", json!("opentelemetry/anthropic")),
        ] {
            assert_eq!(properties[name], expected, "{name}");
        }
    }

    #[tokio::test]
    async fn json_and_the_vercel_sdk() {
        let body = json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
        "traceId": "ABCD", "spanId": "01", "name": "ai.generateText.doGenerate",
        "startTimeUnixNano": "1760000000000000000", "endTimeUnixNano": "1760000002000000000",
        "attributes": [
            {"key": "ai.operationId", "value": {"stringValue": "ai.generateText.doGenerate"}},
            {"key": "ai.model.id", "value": {"stringValue": "gpt-4o"}},
            {"key": "ai.response.text", "value": {"stringValue": "Hello"}},
            {"key": "ai.usage.completionTokens", "value": {"intValue": "5"}},
        ]}]}]}]});
        let body = body.to_string().into_bytes();
        let (status, first) = send("application/json", "phc_test_1", body.clone()).await;
        assert_eq!((status, first.len()), (StatusCode::OK, 1));
        assert_eq!(first[0].event, "$ai_generation");
        let properties = read_properties(&first[0].properties);
        assert_eq!(properties["$ai_output_tokens"], 5);
        assert_eq!(properties["$ai_output_choices"][0]["content"], "Hello");
        assert_eq!(properties["$ai_trace_id"], "abcd");
        // Sent again, it is the same event.
        let (_, second) = send("application/json", "phc_test_1", body).await;
        assert_eq!(first[0].uuid, second[0].uuid);
    }

    #[tokio::test]
    async fn refuses() {
        let status = async |kind: &str, token: &str, body: Vec<u8>| send(kind, token, body).await.0;
        assert_eq!(status("application/json", "", b"{}".to_vec()).await, 401);
        assert_eq!(
            status("application/json", "phx_personal", b"{}".to_vec()).await,
            401
        );
        assert_eq!(
            status("application/json", "phc_test_1", b"{".to_vec()).await,
            400
        );
        assert_eq!(
            status("application/x-protobuf", "phc_test_1", vec![0xff; 9]).await,
            400
        );
        let many = |count| {
            let chat = || vec![text("gen_ai.operation.name", "chat")];
            export((0..count).map(|_| span(1, None, chat())).collect())
        };
        assert_eq!(
            status("application/x-protobuf", "phc_test_1", many(100)).await,
            200
        );
        assert_eq!(
            status("application/x-protobuf", "phc_test_1", many(101)).await,
            400
        );
        let large = vec![b' '; SENT_BYTES + 1];
        assert_eq!(status("application/json", "phc_test_1", large).await, 413);
    }

    /// The most memory that this process ever had. Each test has a process of its own.
    #[cfg(target_os = "linux")]
    fn peak_megabytes() -> usize {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status.lines().find(|line| line.starts_with("VmHWM:"));
        let number = line.unwrap().split_whitespace().nth(1).unwrap();
        number.parse::<usize>().unwrap() / 1024
    }

    /// Anybody can send these, also without knowing a token.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn small_requests_do_not_need_much_memory() {
        let resource = |spans: Vec<proto::Span>| {
            let attributes = vec![text("a", &"x".repeat(1 << 20))];
            let resource_spans = vec![proto::ResourceSpans {
                resource: Some(proto::Resource { attributes }),
                scope_spans: vec![proto::ScopeSpans { spans }],
            }];
            proto::Export { resource_spans }.encode_to_vec()
        };
        // What all spans of a request share, with as many spans as it may have.
        let shared = resource((0..1000).map(|_| span(1, None, vec![])).collect());
        let chat = || vec![text("gen_ai.operation.name", "chat")];
        let copied = resource((0..100).map(|_| span(1, None, chat())).collect());
        // Calls with a high number.
        let call = |n| text(&format!("gen_ai.prompt.{n}.tool_calls.100.id"), "x");
        let calls = export(vec![span(1, None, (0..5_000).map(call).collect())]);
        // Many small values.
        let zeros = vec!["0"; 5_000_000].join(",");
        let json = format!("{{\"resourceSpans\":[{zeros}]}}").into_bytes();
        let list = proto::List {
            values: vec![proto::AnyValue::default(); 5_000_000],
        };
        let list = pair("gen_ai.x", proto::Any::Array(list));
        let values = export(vec![span(1, None, vec![list])]);
        // The same inside of a text, where the message has one value.
        let lists = format!("[{}]", vec!["[0]"; 3_000_000].join(","));
        let chat = text("gen_ai.operation.name", "chat");
        let input = text("gen_ai.input.messages", &lists);
        let inside = export(vec![span(1, None, vec![chat, input])]);
        let mut wrong = vec![];
        for (name, kind, body, expected) in [
            ("shared", "application/x-protobuf", shared, 200),
            ("copied", "application/x-protobuf", copied, 413),
            ("calls", "application/x-protobuf", calls, 200),
            ("json", "application/json", json, 413),
            ("values", "application/x-protobuf", values, 413),
            ("inside", "application/x-protobuf", inside, 200),
        ] {
            let mut zip = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            std::io::Write::write_all(&mut zip, &body).unwrap();
            drop(body);
            let body = zip.finish().unwrap();
            // The next peak is that of this request.
            std::fs::write("/proc/self/clear_refs", "5").unwrap();
            let before = peak_megabytes();
            let sent = body.len();
            let status = send_zipped(kind, body).await;
            let used = peak_megabytes() - before;
            println!("{name}: {sent} bytes, {used} MB, {status}");
            if used > 150 || status != expected {
                wrong.push(name);
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[cfg(target_os = "linux")]
    async fn send_zipped(kind: &str, body: Vec<u8>) -> StatusCode {
        let app = routes().split_for_parts().0.with_state(context());
        let request = Request::post("/i/v0/ai/otel")
            .header("content-type", kind)
            .header("content-encoding", "gzip")
            .header("authorization", "Bearer phc_test_1")
            .body(Body::from(body))
            .unwrap();
        app.oneshot(request).await.unwrap().status()
    }
}
