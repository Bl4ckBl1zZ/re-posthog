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
const LEFT_OUT: [&str; 1] = ["POST /api/logout/"];
/// A request with little data is done by then.
const PATIENCE: Duration = Duration::from_secs(15);
/// Places in one body.
const PLACES: usize = 60;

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
fn fields(doc: &Value, schema: &Value) -> BTreeMap<String, Value> {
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

struct Tester {
    world: World,
    doc: Value,
    routes: Vec<Route>,
    made: std::cell::Cell<u32>,
}

impl Tester {
    /// Fine, or what is wrong.
    async fn send(&self, route: &Route, ask: &Ask) -> Option<&'static str> {
        let mut request = Request::builder()
            .method(route.method.as_str())
            .uri(&ask.path)
            .body(Body::from(ask.body.clone().unwrap_or_default()))
            .unwrap();
        *request.headers_mut() = self.world.owner.headers();
        if ask.body.is_some() {
            let kind = HeaderValue::from_static("application/json");
            request.headers_mut().insert(header::CONTENT_TYPE, kind);
        }
        let answer = AssertUnwindSafe(self.world.server.send(request)).catch_unwind();
        match tokio::time::timeout(PATIENCE, answer).await {
            Err(_) => Some("takes too long"),
            Ok(Err(_)) => Some("panics"),
            Ok(Ok(reply)) => (reply.status == 500).then_some("500"),
        }
    }

    /// Makes a thing that this route is about, if there is a `POST` for its list.
    async fn thing(&self, route: &Route) -> Option<(String, String)> {
        let (list, rest) = self.routes.iter().find_map(|create| {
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
        for name in of("query") {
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
        let Some(body) = body.filter(|_| route.method != "DELETE") else {
            return asks;
        };
        let mut push = |place: String, body: String| {
            asks.push(Ask {
                place,
                path: good.clone(),
                body: Some(body),
            });
        };
        push("body = {".into(), "{".into());
        push("body = nothing".into(), String::new());
        push("body = as it is".into(), body);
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

#[tokio::test(flavor = "multi_thread")]
async fn bad_input_is_no_server_error() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .without_time()
        .with_writer(move || writer.clone())
        .init();
    let panics = log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let text = format!("{info}\n");
        panics.0.lock().unwrap().extend(text.as_bytes());
    }));
    let mut world = world().await;
    let context = &mut world.server.context;
    let persons = Arc::new(app_persons::PgPersons::new(context.postgres.clone()));
    context.persons = persons.clone();
    context.query = Arc::new(Engine::new(
        context.postgres.clone(),
        Database::of(context),
        context.teams.clone(),
        persons,
        1 << 20,
    ));
    let accounts = axum::Extension(world.server.accounts.clone());
    world.server.router = app_api::router(Some(context.clone())).layer(accounts);
    let mut routes = routes();
    routes.extend(hidden());
    let tester = Tester {
        world,
        doc: serde_json::to_value(app_api::openapi()).unwrap(),
        routes,
        made: Default::default(),
    };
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
        for ask in wrong.into_iter().take(40) {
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
    println!("{count} requests");
    assert!(
        faults.is_empty(),
        "{} faults\n{}",
        faults.len(),
        faults.join("\n")
    );
    assert!(count > 10_000 || !only.is_empty(), "{count}");
}
