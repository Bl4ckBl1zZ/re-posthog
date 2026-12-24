//! Sends odd values to every route that is in the document, as the owner of the project: in
//! the path, in the query, and at each place of the body. Whatever a client sends, a 500 is
//! a mistake of ours. The databases and queries are the real ones.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_query::engine::Engine;
use app_query::execute::Database;
use futures::FutureExt as _;

use super::*;

/// Would take the rights of the caller away.
pub const LEFT_OUT: [&str; 1] = ["POST /api/logout/"];
/// A request with little data is done by then.
const PATIENCE: Duration = Duration::from_secs(15);
/// Places in one body.
const PLACES: usize = 60;
const AS_IT_IS: &str = "as it is";

fn odd() -> Vec<Value> {
    vec![
        Value::Null,
        json!(""),
        json!("a\0b"),
        json!("x".repeat(70_000)),
        json!("🦔%_\\'\""),
        json!("0"),
        json!("-1"),
        json!("99999999999999999999"),
        json!("2026-13-45"),
        json!("0000-01-01T00:00:00Z"),
        json!("+262000-01-01T00:00:00Z"),
        json!(Uuid::from_u128(7)),
        json!(0),
        json!(-1),
        json!(1.5),
        json!(i32::MAX),
        json!(i64::MAX),
        json!(u64::MAX),
        json!(1e300),
        json!(true),
        json!([]),
        json!([null]),
        json!(["a\0b"]),
        json!([i64::MAX]),
        json!({}),
        json!({ "a\0b": "a\0b" }),
        json!({ "id": i64::MAX, "key": "a\0b", "type": "x", "value": null }),
    ]
}

/// In the address. All but the first are escaped as they must be.
const ODD_TEXTS: [&str; 13] = [
    "%FF",
    "%00",
    "a%00b",
    "0",
    "-1",
    "1.5",
    "2147483648",
    "9223372036854775807",
    "99999999999999999999",
    "%F0%9F%A6%94%25%27%22",
    "2026-13-45",
    "%2B262000-01-01T00%3A00%3A00Z",
    "%5B%7B%22key%22%3A%22a%5Cu0000b%22%7D%5D",
];

/// The names of the fields of a body, also of those that can be left out.
pub fn fields(doc: &Value, schema: &Value) -> BTreeMap<String, Value> {
    if let Some(name) = schema["$ref"].as_str() {
        return fields(doc, doc.pointer(name.trim_start_matches('#')).unwrap());
    }
    let mut all = BTreeMap::new();
    for choice in ["allOf", "oneOf", "anyOf"] {
        for part in schema[choice].as_array().into_iter().flatten() {
            all.extend(fields(doc, part));
        }
    }
    for (name, schema) in schema["properties"].as_object().into_iter().flatten() {
        all.insert(name.clone(), example(doc, schema, 0));
    }
    all
}

/// Everything in a value, with the way to it.
fn places(value: &Value, way: &str, all: &mut Vec<String>) {
    let escape = |name: &str| name.replace('~', "~0").replace('/', "~1");
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                let way = format!("{way}/{}", escape(name));
                all.push(way.clone());
                places(value, &way, all);
            }
        }
        Value::Array(items) => {
            for (at, value) in items.iter().enumerate() {
                let way = format!("{way}/{at}");
                all.push(way.clone());
                places(value, &way, all);
            }
        }
        _ => {}
    }
}

#[derive(Clone)]
struct Ask {
    /// Where the odd value is, and what it is.
    place: String,
    path: String,
    /// As sent.
    body: Option<String>,
}

/// Fields in the query of routes that are not in the document.
const QUERY: [&str; 14] = [
    "token",
    "api_key",
    "v",
    "ver",
    "_",
    "ip",
    "compression",
    "config",
    "stage",
    "tag",
    "label",
    "send_cohorts",
    "date_from",
    "only_evaluate_survey_feature_flags",
];

const SDK_HEADERS: [(&str, &str); 5] = [
    ("user-agent", "test/1.0"),
    ("posthog-sdk-info", "posthog-test/1.0.0"),
    ("posthog-attempt", "1"),
    ("posthog-request-id", "00000000-0000-4000-8000-000000000001"),
    ("posthog-request-timestamp", "2026-01-01T00:00:00Z"),
];

/// Who asks at such a route.
fn sdk(route: &str, token: &str, world: &World) -> As {
    if route == MCP || BY_KEY.contains(&route) {
        return world.reads.clone();
    }
    // The newer ones have the token in a header.
    let path = route.split_once(' ').unwrap().1;
    if path.contains("/v1/") || path.contains("/i/v0/ai") {
        As::Key(token.to_owned())
    } else {
        As::Nobody
    }
}

/// A good body.
fn sdk_body(path: &str) -> Value {
    let time = "2026-01-01T00:00:00Z";
    let mut event = json!({
        "event": "x", "distinct_id": "ann", "uuid": Uuid::now_v7(), "timestamp": time,
        "properties": {
            "token": "{token}", "distinct_id": "ann", "$session_id": Uuid::now_v7(),
            "$window_id": "w", "$set": { "a": 1 }, "$set_once": { "a": 1 },
            "$groups": { "company": "x" }, "$group_set": { "a": 1 }, "$group_type": "company",
            "$group_key": "x", "$anon_distinct_id": "b", "$ip": "1.1.1.1", "$ai_input": "x",
            "$elements": [{ "tag_name": "a", "attributes": {} }], "$survey_id": "x",
        },
    });
    let mut one = event.clone();
    one["api_key"] = json!("{token}");
    let attributes = json!([{ "key": "a", "value": { "stringValue": "x" } }]);
    let resource = json!({ "attributes": attributes });
    match path {
        "/flags" | "/decide" => json!({
            "token": "{token}", "distinct_id": "ann", "person_properties": { "a": 1 },
            "groups": { "company": "x" }, "group_properties": { "company": { "a": 1 } },
            "$anon_distinct_id": "b", "$device_id": "x", "flag_keys_to_evaluate": ["x"],
            "evaluation_contexts": ["x"], "evaluation_runtime": "client",
            "geoip_disable": true, "disable_flags": false,
            "person_property_keys_known_absent": ["x"],
        }),
        "/e" | "/capture" | "/track" => one,
        "/engage" => json!({ "api_key": "{token}", "distinct_id": "ann", "$set": { "a": 1 } }),
        "/s" => {
            one["event"] = json!("$snapshot");
            one["properties"]["$snapshot_data"] =
                json!([{ "type": 3, "timestamp": 1_767_225_600_000_i64, "data": { "source": 1 } }]);
            one
        }
        "/i/v1/analytics/events" | "/i/v1/ai/events" => {
            if path == "/i/v1/ai/events" {
                event["event"] = json!("$ai_generation");
            }
            json!({ "created_at": time, "historical_migration": false, "batch": [event] })
        }
        "/mcp" => json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "x", "arguments": { "a": 1 }, "cursor": "x" },
        }),
        path if path.ends_with("/logs") => json!({ "resourceLogs": [{
            "resource": resource,
            "scopeLogs": [{ "scope": { "name": "x" }, "logRecords": [{
                "timeUnixNano": "1767225600000000000", "severityNumber": 9, "severityText": "INFO",
                "body": { "stringValue": "x" }, "attributes": attributes,
                "traceId": "5b8efff798038103d269b633813fc60c", "spanId": "eee19b7ec3c1b174",
            }] }],
        }] }),
        path if path.ends_with("/traces") || path.ends_with("/otel") => json!({ "resourceSpans": [{
            "resource": resource,
            "scopeSpans": [{ "scope": { "name": "x" }, "spans": [{
                "traceId": "5b8efff798038103d269b633813fc60c", "spanId": "eee19b7ec3c1b174",
                "parentSpanId": "", "name": "x", "kind": 2,
                "startTimeUnixNano": "1767225600000000000", "endTimeUnixNano": "1767225601000000000",
                "attributes": [{ "key": "gen_ai.system", "value": { "stringValue": "x" } }],
                "events": [{ "timeUnixNano": "1767225600000000000", "name": "x", "attributes": [] }],
                "links": [], "status": { "code": 1, "message": "x" },
            }] }],
        }] }),
        "/i/v0/ai/batch" => {
            event["event"] = json!("$ai_generation");
            json!({ "api_key": "{token}", "batch": [event] })
        }
        _ => json!({
            "api_key": "{token}", "batch": [event], "sent_at": time, "historical_migration": false,
        }),
    }
}

pub struct Tester {
    /// Of the project, if the routes are those of SDKs.
    token: Option<String>,
    pub world: World,
    pub doc: Value,
    pub routes: Vec<Route>,
    /// Also those of the other parts.
    every: Vec<Route>,
    made: std::cell::Cell<u32>,
    /// Answers to requests without odd values.
    refused: std::cell::RefCell<BTreeMap<String, String>>,
}

impl Tester {
    pub fn new(world: World, routes: Vec<Route>) -> Self {
        let mut every = self::routes();
        every.extend(hidden());
        Self {
            every,
            token: world.ids.get("token").cloned(),
            world,
            doc: serde_json::to_value(app_api::openapi()).unwrap(),
            routes,
            made: Default::default(),
            refused: Default::default(),
        }
    }

    /// Fine, or what is wrong.
    async fn send(&self, route: &Route, ask: &Ask) -> Option<&'static str> {
        let mut request = Request::builder()
            .method(route.method.as_str())
            .uri(&ask.path)
            .body(Body::from(ask.body.clone().unwrap_or_default()))
            .unwrap();
        *request.headers_mut() = match &self.token {
            Some(token) => sdk(&route.name, token, &self.world).headers(),
            None => self.world.owner.headers(),
        };
        if self.token.is_some() {
            for (name, value) in SDK_HEADERS {
                let value = HeaderValue::from_static(value);
                request.headers_mut().insert(name, value);
            }
        }
        if ask.body.is_some() {
            let kind = HeaderValue::from_static("application/json");
            request.headers_mut().insert(header::CONTENT_TYPE, kind);
        }
        let answer = AssertUnwindSafe(self.world.server.send(request)).catch_unwind();
        match tokio::time::timeout(PATIENCE, answer).await {
            Err(_) => Some("takes too long"),
            Ok(Err(_)) => Some("panics"),
            Ok(Ok(reply)) => {
                if ask.place == AS_IT_IS && !reply.status.is_success() {
                    let text = reply.body.to_string().chars().take(200).collect::<String>();
                    let text = format!("{} {text}", reply.status);
                    self.refused.borrow_mut().insert(route.name.clone(), text);
                }
                (reply.status == 500).then_some("500")
            }
        }
    }

    /// Makes a thing that this route is about, if there is a `POST` for its list.
    pub async fn thing(&self, route: &Route) -> Option<(String, String)> {
        let (list, rest) = self.every.iter().find_map(|create| {
            let list = create.path.trim_end_matches('/');
            let rest = route.path.strip_prefix(list)?.strip_prefix("/{")?;
            let is_list = create.method == "POST"
                && is_in_project(list)
                && !NEEDS_MORE.contains(&create.name.as_str());
            is_list.then_some((create, rest))
        })?;
        let title = rest.split_once('}')?.0;
        let mut create = list.clone();
        self.made.set(self.made.get() + 1);
        for name in ["name", "key", "template_name"] {
            if let Some(text) = create.body.get_mut(name) {
                *text = json!(format!("a-thing-{}", self.made.get()));
            }
        }
        let path = self.world.path(&create, &self.world.ids, None);
        let new = self.world.ask(&self.world.owner, &create, &path).await;
        let id = match &new.body[title] {
            Value::Null => &new.body["id"],
            id => id,
        };
        let id = id.as_str().map_or(id.to_string(), str::to_owned);
        (id != "null").then(|| (title.to_owned(), id))
    }

    fn asks(&self, route: &Route, thing: Option<(&str, &str)>) -> Vec<Ask> {
        let world = &self.world;
        let good = world.path(route, &world.ids, thing);
        let body = (!route.body.is_null()).then(|| route.body.to_string());
        let mut asks = Vec::new();
        for name in route.ids.keys() {
            for text in ODD_TEXTS {
                asks.push(Ask {
                    place: format!("{{{name}}} = {text}"),
                    path: world.path(route, &world.ids, Some((name, text))),
                    body: body.clone(),
                });
            }
        }
        let method = route.method.to_lowercase();
        let operation = &self.doc["paths"][&route.path][&method];
        let of = |place: &'static str| {
            let all = operation["parameters"].as_array().into_iter().flatten();
            let all = all.filter(move |parameter| parameter["in"] == place);
            all.map(|parameter| parameter["name"].as_str().unwrap().to_owned())
        };
        let bare = good.split('?').next().unwrap();
        let undocumented = QUERY.map(str::to_owned).into_iter();
        let undocumented = undocumented.filter(|_| operation.is_null());
        for name in of("query").chain(undocumented) {
            for text in ODD_TEXTS.iter().copied().chain([""]) {
                // The others keep their values.
                let rest = good.split_once('?').map_or("", |(_, query)| query);
                let rest = rest.split('&').filter(|pair| {
                    !pair.is_empty() && pair.split('=').next() != Some(name.as_str())
                });
                let query: Vec<String> = rest
                    .map(str::to_owned)
                    .chain([format!("{name}={text}")])
                    .collect();
                asks.push(Ask {
                    place: format!("?{name}={text}"),
                    path: format!("{bare}?{}", query.join("&")),
                    body: body.clone(),
                });
            }
        }
        // Deletes what the others need.
        if route.method != "DELETE" {
            asks.push(Ask {
                place: AS_IT_IS.into(),
                path: good.clone(),
                body: body.clone(),
            });
        }
        if body.is_none() || route.method == "DELETE" {
            return asks;
        }
        let mut push = |place: String, body: String| {
            asks.push(Ask {
                place,
                path: good.clone(),
                body: Some(body),
            });
        };
        push("body = {".into(), "{".into());
        push("body = nothing".into(), String::new());
        for value in odd() {
            push(format!("body = {}", short(&value)), value.to_string());
        }
        let schema = &operation["requestBody"]["content"]["application/json"]["schema"];
        let mut whole = route.body.clone();
        let mut ways = Vec::new();
        places(&whole, "", &mut ways);
        ways.truncate(PLACES);
        for (name, example) in fields(&self.doc, schema) {
            if whole.get(&name).is_none() && whole.is_object() {
                let mut with = whole.clone();
                with[&name] = example;
                for value in odd() {
                    let what = format!("/{name} = {}", short(&value));
                    with[&name] = value;
                    push(what, with.to_string());
                }
            }
        }
        for way in ways {
            let before = whole.pointer(&way).cloned().unwrap();
            for value in odd() {
                let what = format!("{way} = {}", short(&value));
                *whole.pointer_mut(&way).unwrap() = value;
                push(what, whole.to_string());
            }
            *whole.pointer_mut(&way).unwrap() = before;
        }
        asks
    }
}

fn short(value: &Value) -> String {
    value.to_string().chars().take(40).collect()
}

/// What the server logs.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(text);
        Ok(text.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Fuller bodies than those that are enough for the other tests: what comes after the first
/// checks of a route is only reached with them.
pub fn full_body(route: &str) -> Option<Value> {
    let uuid = Uuid::from_u128(7);
    let pro = json!({ "key": "plan", "value": ["pro"], "operator": "exact", "type": "person" });
    let (method, path) = route.split_once(' ').unwrap();
    let last = path.split_once("_id}/").map_or(path, |(_, rest)| rest);
    let last = last.trim_end_matches('/');
    Some(match (method, last) {
        ("POST", "query") => json!({ "query": { "kind": "HogQLQuery", "query": "select 1" } }),
        ("POST", "alerts/simulate") => {
            json!({ "insight": 1, "date_from": "-7d", "series_index": 0, "detector_config": {} })
        }
        ("POST", "batch_exports/test") => json!({
            "name": "x", "interval": "hour", "format": "jsonl", "bucket": "b",
            "access_key_id": "k", "secret_access_key": "s", "endpoint": "http://127.0.0.1:1",
        }),
        ("POST", "batch_exports/{id}/runs") => {
            json!({ "from": "2026-01-01T00:00:00Z", "to": "2026-01-01T02:00:00Z" })
        }
        ("POST", "dashboards/bulk_delete") => json!({ "ids": [1] }),
        ("POST", "dashboards/create_from_template_json") => json!({ "template": {
            "template_name": "x", "tiles": [{ "type": "TEXT", "body": "x" }],
        } }),
        ("POST", "error_tracking/issues/bulk") => json!({ "ids": [uuid], "status": "resolved" }),
        ("POST", "error_tracking/rules/{kind}") => {
            json!({ "filters": { "type": "AND", "values": [pro] }, "description": "x" })
        }
        ("POST", "experiments/calculate_running_time") => json!({
            "baseline_value": 0.1, "minimum_detectable_effect": 5, "metric_type": "funnel",
        }),
        ("POST", "experiments/bulk_update_tags") => {
            json!({ "ids": [1], "action": "add", "tags": ["x"] })
        }
        ("POST", "feature_flags/{id}/test_evaluation") => {
            json!({ "distinct_id": "ann", "person_properties": { "a": 1 }, "groups": {} })
        }
        ("PATCH", "cohorts/{id}/add_persons_to_static_cohort") => json!({ "person_ids": [uuid] }),
        ("POST", "insights/viewed") => json!({ "insight_ids": [1] }),
        ("POST", "logs/facet_values") => json!({ "query": {
            "facetField": "service_name", "dateRange": { "date_from": "-1d", "date_to": null },
            "serviceNames": ["x"], "searchTerm": "x", "limit": 10,
        } }),
        ("POST", "logs/sampling_rules") => json!({
            "name": "x", "rule_type": "severity", "config": {}, "enabled": true,
        }),
        ("POST", "logs/sampling_rules/reorder") => json!({ "ordered_ids": [uuid] }),
        ("PATCH", "persons/{id}") => json!({ "properties": { "a": 1 } }),
        ("POST", "persons/bulk_delete") => json!({ "ids": [uuid], "delete_events": false }),
        ("POST", "persons/{id}/merge") => json!({ "ids": [uuid] }),
        ("POST", "persons/{id}/update_property") => json!({ "key": "a", "value": 1 }),
        ("POST", "saved_views") => json!({
            "context": "events", "name": "x", "columns": ["event"], "filters": {},
        }),
        ("POST", "session_recordings/bulk_delete") => json!({ "session_recording_ids": ["x"] }),
        ("POST", "scheduled_changes") => json!({
            "model_name": "FeatureFlag", "record_id": "1", "scheduled_at": "2099-01-01T00:00:00Z",
            "payload": { "operation": "update_status", "value": true },
        }),
        ("POST", "subscriptions") => json!({
            "target_type": "email", "target_value": "ann@example.test", "frequency": "weekly",
            "interval": 1, "start_date": "2026-01-01T00:00:00Z", "insight": 1, "title": "x",
        }),
        ("POST", "alerts") => json!({
            "name": "x", "insight": 1, "threshold": { "configuration": {
                "type": "absolute", "bounds": { "upper": 1 } } },
            "condition": { "type": "absolute_value" }, "calculation_interval": "daily",
            "config": { "type": "TrendsAlertConfig", "series_index": 0 },
        }),
        ("POST", "surveys/{id}/duplicate_to_projects") => json!({ "target_team_ids": [1] }),
        (_, path) if path.ends_with("/invites") => json!({ "target_email": "ann@example.test" }),
        ("POST", "/api/reset") => json!({ "email": "ann@example.test" }),
        _ => return None,
    })
}

/// Every fourth route, so that the parts run side by side.
async fn attack_part(part: usize) {
    let routes = routes().into_iter().chain(hidden());
    let routes = routes.enumerate().filter(|(at, _)| at % 4 == part);
    let routes = routes.map(|(_, mut route)| {
        route.body = full_body(&route.name).unwrap_or(route.body);
        route
    });
    attack(routes.collect(), false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_no_server_error_1() {
    attack_part(0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_no_server_error_2() {
    attack_part(1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_no_server_error_3() {
    attack_part(2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_no_server_error_4() {
    attack_part(3).await;
}

/// The routes of SDKs and servers. They are not in the document, so their fields are here.
#[tokio::test(flavor = "multi_thread")]
async fn bad_input_of_sdks_is_no_server_error() {
    let lists = [&BY_TOKEN[..], &BY_KEY, &[MCP], &OPEN, &OAUTH].concat();
    let routes = lists.into_iter().map(|name| {
        let (method, path) = name.split_once(' ').unwrap();
        let names = path.split('{').skip(1);
        let names = names.map(|part| part.split('}').next().unwrap().to_owned());
        Route {
            name: name.to_owned(),
            method: method.to_owned(),
            path: path.to_owned(),
            ids: names
                .map(|name| (name, json!({ "type": "string" })))
                .collect(),
            query: "?token={token}".to_owned(),
            body: match method {
                "GET" => Value::Null,
                _ => sdk_body(path),
            },
        }
    });
    attack(routes.collect(), true).await;
}

/// Persons and queries out of the databases, and not those that tests have.
pub fn use_databases(server: &mut Server) {
    let context = &mut server.context;
    let persons = Arc::new(app_persons::PgPersons::new(context.postgres.clone()));
    context.persons = persons.clone();
    context.query = Arc::new(Engine::new(
        context.postgres.clone(),
        Database::of(context),
        context.teams.clone(),
        persons,
        1 << 20,
    ));
    let accounts = axum::Extension(server.accounts.clone());
    server.router = app_api::router(Some(context.clone())).layer(accounts);
}

async fn attack(mut routes: Vec<Route>, is_sdk: bool) {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .without_time()
        .with_writer(move || writer.clone())
        .try_init()
        .expect("each test in a process of its own: use cargo nextest");
    let panics = log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!("{info}\n");
        panics.0.lock().unwrap().extend(text.as_bytes());
    }));
    let mut world = world().await;
    use_databases(&mut world.server);
    if is_sdk {
        let token = "SELECT api_token FROM teams WHERE id = $1::bigint";
        let token = sqlx::query_scalar(token).bind(world.ids["team_id"].parse::<i64>().unwrap());
        let token: String = token.fetch_one(&world.server.pool).await.unwrap();
        for route in &mut routes {
            route.query = route.query.replace("{token}", &token);
            route.body = match route.body.to_string().replace("{token}", &token).as_str() {
                "null" => Value::Null,
                body => serde_json::from_str(body).unwrap(),
            };
        }
        world.ids.insert("token", token);
    }
    let tester = Tester::new(world, routes);
    let only = std::env::var("ONLY_ROUTE").unwrap_or_default();
    let (mut faults, mut count) = (Vec::new(), 0);
    for route in &tester.routes {
        if LEFT_OUT.contains(&route.name.as_str()) || !route.name.contains(&only) {
            continue;
        }
        let thing = tester.thing(route).await;
        let thing = thing.as_ref().map(|(title, id)| (&**title, &**id));
        let asks = tester.asks(route, thing);
        count += asks.len();
        let start = std::time::Instant::now();
        let wrong = futures::stream::iter(asks)
            .map(async |ask| (tester.send(route, &ask).await, ask))
            .buffer_unordered(16);
        let wrong = wrong.filter_map(async |(wrong, ask)| wrong.map(|_| ask));
        let wrong: Vec<Ask> = wrong.collect().await;
        if start.elapsed().as_secs() > 5 {
            println!("{} took {:?}", route.name, start.elapsed());
        }
        // One after the other, so that the lines of the log are theirs.
        let mut reasons: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let all = wrong.len();
        if all > 0 {
            println!("{}: {all}, such as {}", route.name, wrong[0].place);
        }
        for ask in wrong.into_iter().take(12) {
            log.0.lock().unwrap().clear();
            let again = tester.send(route, &ask).await;
            let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
            let text: String = text.trim().chars().take(400).collect();
            let text = format!("{}: {text}", again.unwrap_or("not again"));
            reasons.entry(text).or_default().push(ask.place);
        }
        for (reason, places) in reasons {
            let some = places[..places.len().min(6)].join("\n      ");
            let count = format!("{} of {all}", places.len());
            let fault = format!(
                "{}\n    {reason}\n      {some}\n      ({count})",
                route.name
            );
            println!("{fault}");
            faults.push(fault);
        }
        let own = format!("/api/projects/{}/actions/", tester.world.ids["team_id"]);
        let owner = tester.world.server.get(&tester.world.owner, &own).await;
        if owner.status != 200 {
            faults.push(format!("{} took the right of the owner", route.name));
            break;
        }
    }
    let _ = std::panic::take_hook();
    // Where a good request is refused, odd ones do not come far.
    let refused = tester.refused.borrow().clone();
    println!(
        "{count} requests. Without odd values {} routes refuse:",
        refused.len()
    );
    for (name, answer) in &refused {
        println!("  {name}: {answer}");
    }
    assert!(
        faults.is_empty(),
        "{} faults\n{}",
        faults.len(),
        faults.join("\n")
    );
    assert!(count > 1000 || !only.is_empty(), "{count}");
}
