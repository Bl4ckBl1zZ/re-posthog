//! Against the lane's databases, with the real query engine.

use std::sync::Arc;
use std::time::Duration;

use app_core::context::Context;
use app_core::ids::UserId;
use app_core::jobs::JobHandler as _;
use app_core::patterns::LeftOut;
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams, MemoryBlobs, MemoryPersons, RecordedJobs};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, TimeDelta, Utc};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::process::{Item, Outcome, Patience, Processor};
use crate::symbols::{DSYM, ELF, HERMES_MAP, PROGUARD, pack, pack_as};

const SCRIPT: &str = "function vendor(){} function app(){}";
const MAP: &str = r#"{"version":3,"file":"bundle.js","sources":["vendor.js","src/app.js"],
    "sourcesContent":["export function vendor() {}","export function app() {}"],
    "names":[],"mappings":"AAAA,UCAA"}"#;

struct Setup {
    context: Context,
    team: Team,
    other: Team,
    processor: Processor,
    jobs: RecordedJobs,
}

async fn setup() -> Setup {
    let mut context = testing::context();
    testing::seed(&context).await;
    let team = testing::new_team(&context).await;
    let other = testing::new_team(&context).await;
    let teams = FakeTeams(vec![Arc::new(team.clone()), Arc::new(other.clone())]);
    let teams = Arc::new(teams);
    context.auth = Arc::new(FakeAuth((*teams).clone()));
    context.teams = teams.clone();
    context.blobs = Arc::new(MemoryBlobs::default());
    let mut config = (*context.config).clone();
    config.allow_private_network = true;
    context.config = Arc::new(config);
    let database = Database {
        read: context.clickhouse_read.clone(),
        control: context.clickhouse.clone(),
    };
    let persons = Arc::new(MemoryPersons::default());
    let engine = Engine::new(context.postgres.clone(), database, teams, persons, 1 << 20);
    context.query = Arc::new(engine);
    let jobs = RecordedJobs::default();
    context.jobs = Arc::new(jobs.clone());
    Setup {
        processor: Processor::new(context.clone()),
        context,
        team,
        other,
        jobs,
    }
}

struct Answer {
    status: StatusCode,
    body: Value,
}

impl Setup {
    async fn request(&self, method: Method, path: &str, caller: &str, body: Value) -> Answer {
        let path = format!("/api/projects/{}/error_tracking/{path}", self.team.id.0);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Test {caller}"))
            .header(header::CONTENT_TYPE, "application/json");
        let body = match body {
            Value::Null => Body::empty(),
            body => Body::from(body.to_string()),
        };
        self.send(request.body(body).unwrap()).await
    }

    async fn send(&self, request: Request<Body>) -> Answer {
        let router = crate::routes().split_for_parts().0;
        let router = router.with_state(self.context.clone());
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&body)
            .unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned().into());
        Answer { status, body }
    }

    /// As the owner of the team.
    async fn ask(&self, method: Method, path: &str, body: Value) -> Value {
        let caller = self.team.id.0.to_string();
        let answer = self.request(method, path, &caller, body).await;
        assert!(answer.status.is_success(), "{path}: {}", answer.body);
        answer.body
    }

    async fn refused(&self, path: &str, body: Value) -> String {
        let caller = self.team.id.0.to_string();
        let answer = self.request(Method::POST, path, &caller, body).await;
        assert_eq!(answer.status, 400, "{path}: {}", answer.body);
        answer.body["code"].as_str().unwrap().to_owned()
    }

    /// Runs an event through the processor. `None`: it is not stored.
    async fn process(&self, properties: &Value, timestamp: DateTime<Utc>) -> Option<Value> {
        let items = [Item {
            uuid: Uuid::now_v7(),
            timestamp,
            is_historical: false,
            properties: properties.to_string(),
            patience: Patience::Later,
        }];
        let start = std::time::Instant::now();
        let outcome = loop {
            let outcomes = self.processor.process(self.team.id, &items).await;
            match outcomes.unwrap().remove(0) {
                Outcome::Waiting => {}
                outcome => break outcome,
            }
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "it never arrives"
            );
            while self.processor.is_loading(self.team.id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        match outcome {
            Outcome::AsItWas => Some(properties.clone()),
            Outcome::Stored(text) => Some(serde_json::from_str(&text).unwrap()),
            Outcome::Dropped | Outcome::Waiting => None,
        }
    }

    /// And stores it, as ingestion does.
    async fn capture(&self, properties: Value, person: u128, at: DateTime<Utc>) -> Option<Value> {
        self.store(properties, person, at, (1, false)).await
    }

    /// The version, and if it was brought in later.
    async fn store(
        &self,
        properties: Value,
        person: u128,
        at: DateTime<Utc>,
        (version, is_historical): (u64, bool),
    ) -> Option<Value> {
        let done = self.process(&properties, at).await?;
        let time = at.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
        let row = json!({
            "team_id": self.team.id.0, "uuid": Uuid::now_v7(), "event": "$exception",
            "distinct_id": format!("d{person}"), "timestamp": time,
            "created_at": time, "properties": done.to_string(),
            "person_id": Uuid::from_u128(person), "person_properties": "{}",
            "session_id": properties["$session_id"].as_str().unwrap_or_default(), "version": version,
            "historical_migration": is_historical,
        });
        let insert = "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, \
            created_at, properties, person_id, person_properties, session_id, version, \
            historical_migration) FORMAT JSONEachRow";
        let insert = self.context.clickhouse.statement(insert);
        insert.insert(row.to_string().into(), None).await.unwrap();
        Some(done)
    }

    /// What destinations are told, without the prefix of the names.
    fn messages(&self) -> Vec<(String, Value)> {
        let jobs = std::mem::take(&mut *self.jobs.0.lock().unwrap());
        let jobs = jobs.into_iter().map(|job| {
            assert_eq!(job.kind, "destinations.internal_event");
            assert_eq!(job.payload["team_id"], self.team.id.0);
            let event = job.payload["event"].as_str().unwrap();
            let event = event.strip_prefix("$error_tracking_issue_").unwrap();
            (event.to_owned(), job.payload.clone())
        });
        jobs.collect()
    }

    async fn issues(&self, query: Value) -> Vec<Value> {
        let list = self.ask(Method::POST, "issues/query", query).await;
        list["results"].as_array().unwrap().clone()
    }

    /// Uploads a source map like `posthog-cli`.
    async fn upload(&self, chunk: &str, data: Vec<u8>, hash: &str) {
        let set = json!({"chunk_id": chunk, "release_id": null, "content_hash": hash,
            "content_length": data.len()});
        let request = json!({"symbol_sets": [set], "force": false, "skip_on_conflict": false});
        let started = self
            .ask(Method::POST, "symbol_sets/bulk_start_upload", request)
            .await;
        let started = &started["id_map"][chunk];
        let url = started["presigned_put_url"].as_str().unwrap();
        let put = Request::put(url).header(header::CONTENT_LENGTH, data.len());
        let answer = self.send(put.body(Body::from(data)).unwrap()).await;
        assert_eq!(answer.status, 204, "{}", answer.body);
        let id = started["symbol_set_id"].as_str().unwrap();
        let hashes = json!({"content_hashes": {id: hash}, "upload_run_id": "x"});
        self.ask(Method::POST, "symbol_sets/bulk_finish_upload", hashes)
            .await;
    }

    async fn member(&self) -> UserId {
        let organization = self.team.organization_id;
        let email = format!("{}@example.com", Uuid::new_v4());
        let user: UserId = sqlx::query_scalar("INSERT INTO users (email) VALUES ($1) RETURNING id")
            .bind(email)
            .fetch_one(&self.context.postgres)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO organization_members (organization_id, user_id, level) \
             VALUES ($1, $2, 1)",
        )
        .bind(organization)
        .bind(user)
        .execute(&self.context.postgres)
        .await
        .unwrap();
        user
    }
}

fn error(kind: &str, message: &str) -> Value {
    json!({"$lib": "posthog-python", "$lib_version": "7.40.0", "big": 12345678901234567890u64,
        "$exception_list": [{"type": kind, "value": message,
            "mechanism": {"handled": false, "type": "generic"}}]})
}

fn python(function: &str) -> Value {
    let mut error = error("ValueError", "bad");
    error["$exception_list"][0]["stacktrace"] = json!({"type": "raw", "frames": [{
        "platform": "python", "filename": "app/shop.py", "function": function, "lineno": 2,
        "context_line": "    pay()", "pre_context": ["def buy():"], "post_context": [],
        "in_app": true}]});
    error
}

fn browser(url: &str, chunk: Option<&str>) -> Value {
    let mut frame = json!({"platform": "web:javascript", "filename": url, "function": "t",
        "lineno": 1, "colno": 11, "in_app": true});
    if let Some(chunk) = chunk {
        frame["chunk_id"] = chunk.into();
    }
    json!({"$lib": "web", "$exception_list": [{"type": "TypeError", "value": "x is undefined",
        "stacktrace": {"type": "raw", "frames": [frame]}}]})
}

fn frame(event: &Value) -> &Value {
    &event["$exception_list"][0]["stacktrace"]["frames"][0]
}

#[tokio::test]
async fn an_exception_gets_an_issue() {
    let s = setup().await;
    let now = Utc::now();
    let first = s.process(&python("buy"), now).await.unwrap();
    assert_eq!(first["$exception_types"], json!(["ValueError"]));
    assert_eq!(first["$exception_values"], json!(["bad"]));
    assert_eq!(first["$exception_sources"], json!(["app/shop.py"]));
    assert_eq!(first["$exception_functions"], json!(["buy"]));
    assert_eq!(first["$exception_handled"], false);
    assert_eq!(first["$exception_fingerprint_version"], "v2");
    assert_eq!(first["big"], 12345678901234567890u64);
    let stack = &first["$exception_list"][0]["stacktrace"];
    assert_eq!(stack["type"], "resolved");
    assert_eq!(frame(&first)["resolved_name"], "buy");

    let same = s.process(&python("buy"), now).await.unwrap();
    assert_eq!(same["$exception_issue_id"], first["$exception_issue_id"]);
    let other = s.process(&python("sell"), now).await.unwrap();
    assert_ne!(other["$exception_issue_id"], first["$exception_issue_id"]);

    let id = first["$exception_issue_id"].as_str().unwrap();
    let issue = s
        .ask(Method::GET, &format!("issues/{id}"), Value::Null)
        .await;
    assert_eq!(issue["name"], "ValueError");
    assert_eq!(issue["description"], "bad");
    assert_eq!(issue["status"], "active");
    assert_eq!(
        issue["fingerprints"][0]["fingerprint"],
        first["$exception_fingerprint"]
    );

    // The code is kept apart.
    let ids = json!({"raw_ids": [frame(&first)["raw_id"], "unknown"]});
    let frames = s.ask(Method::POST, "stack_frames/batch_get", ids).await;
    let context = &frames["results"][0]["context"];
    assert_eq!(context["line"], json!({"number": 2, "line": "    pay()"}));
    assert_eq!(context["before"][0]["number"], 1);
    assert_eq!(frames["results"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_client_can_choose_the_fingerprint() {
    let s = setup().await;
    let mut a = error("A", "1");
    a["$exception_fingerprint"] = "checkout".into();
    a["$issue_name"] = "Checkout fails".into();
    let mut b = error("B", "2");
    b["$exception_fingerprint"] = "checkout".into();
    let a = s.process(&a, Utc::now()).await.unwrap();
    let b = s.process(&b, Utc::now()).await.unwrap();
    assert_eq!(a["$exception_fingerprint"], "checkout");
    assert_eq!(a["$exception_issue_id"], b["$exception_issue_id"]);
    let path = format!("issues/{}", a["$exception_issue_id"].as_str().unwrap());
    assert_eq!(
        s.ask(Method::GET, &path, Value::Null).await["name"],
        "Checkout fails"
    );
}

#[tokio::test]
async fn issues_copied_from_posthog_go_on() {
    let s = setup().await;
    let (list, _) = crate::stack::parse(&error("Old", "id 12")["$exception_list"]).unwrap();
    let old = crate::fingerprint::automatic(&list, None).pop().unwrap();
    assert_eq!(old.version, Some("v1"));
    let id = Uuid::now_v7();
    let db = &s.context.postgres;
    let issue = sqlx::query("INSERT INTO error_issues (id, team_id, name) VALUES ($1, $2, 'Old')");
    issue.bind(id).bind(s.team.id).execute(db).await.unwrap();
    let known = sqlx::query(
        "INSERT INTO error_fingerprints (team_id, fingerprint, issue_id) VALUES ($1, $2, $3)",
    );
    known
        .bind(s.team.id)
        .bind(&old.value)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    let event = s.process(&error("Old", "id 12"), Utc::now()).await.unwrap();
    assert_eq!(event["$exception_issue_id"], json!(id));
    assert_eq!(event["$exception_fingerprint_version"], "v1");
}

#[tokio::test]
async fn malformed_exceptions_are_stored_without_an_issue() {
    let s = setup().await;
    for list in [json!([]), json!("text"), json!([5]), Value::Null] {
        let event = json!({"$exception_list": list, "a": 1});
        let event = s.process(&event, Utc::now()).await.unwrap();
        assert!(event["$cymbal_errors"][0].is_string());
        assert_eq!(event["a"], 1);
        assert!(event.get("$exception_issue_id").is_none());
    }
    let nul = s.process(&error("A\0", "b\0"), Utc::now()).await.unwrap();
    assert_eq!(nul["$exception_types"], json!(["A\u{fffd}"]));
}

#[tokio::test]
async fn uploaded_source_maps() {
    let s = setup().await;
    let url = "https://shop.invalid/bundle.js";
    let chunk = Uuid::new_v4().to_string();
    let before = s
        .process(&browser(url, Some(&chunk)), Utc::now())
        .await
        .unwrap();
    assert_eq!(frame(&before)["source"], "/bundle.js");
    assert!(frame(&before)["resolve_failure"].is_string());

    s.upload(&chunk, pack(SCRIPT, MAP).unwrap(), "hash-1").await;
    let after = s
        .process(&browser(url, Some(&chunk)), Utc::now())
        .await
        .unwrap();
    let found = frame(&after);
    assert_eq!(found["source"], "src/app.js", "{found}");
    assert_eq!(
        (&found["line"], &found["resolved"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(found["junk_drawer"]["raw_frame"]["colno"], 11);
    let ids = json!({"raw_ids": [found["raw_id"]]});
    let code = s.ask(Method::POST, "stack_frames/batch_get", ids).await;
    assert_eq!(
        code["results"][0]["context"]["line"]["line"],
        "export function app() {}"
    );

    // The same for a server.
    let mut node = browser("", Some(&chunk));
    node["$exception_list"][0]["stacktrace"]["frames"][0]["platform"] = "node:javascript".into();
    let node = s.process(&node, Utc::now()).await.unwrap();
    assert_eq!(frame(&node)["source"], "src/app.js");

    // The list has it, with its file.
    let list = format!("symbol_sets/?ref={chunk}&limit=1");
    let list = s.ask(Method::GET, &list, Value::Null).await;
    assert_eq!(
        (&list["count"], &list["results"][0]["ref"]),
        (&json!(1), &json!(chunk))
    );
    let id = list["results"][0]["id"].as_str().unwrap();
    let path = format!("symbol_sets/{id}/download/");
    let download = s.ask(Method::GET, &path, Value::Null).await;
    let url = download["url"].as_str().unwrap();
    let file = Request::get(url).body(Body::empty()).unwrap();
    assert_eq!(s.send(file).await.status, 200);
    // An address for reading is not one for writing.
    let file = Request::put(url).body(Body::from("x")).unwrap();
    assert_eq!(s.send(file).await.status, 403);

    let path = format!("symbol_sets/{id}");
    s.ask(Method::DELETE, &path, Value::Null).await;
    let gone = s
        .process(&browser("", Some(&chunk)), Utc::now())
        .await
        .unwrap();
    assert_eq!(frame(&gone)["resolved"], false);
}

/// Anybody can send these. One that Postgres refuses would stop the events of its project.
#[tokio::test]
async fn nul_in_any_field_of_a_frame() {
    let s = setup().await;
    for frame in [
        json!({"platform": "web:javascript", "chunk_id": "a\0", "lineno": 1, "colno": 1}),
        json!({"platform": "node:javascript", "chunk_id": "a\0", "lineno": 1, "colno": 1,
            "context_line": "x"}),
        json!({"platform": "java", "map_id": "a\0", "module": "\0", "function": "\0"}),
        json!({"platform": "custom", "lang": "a\0", "lineno": 1, "context_line": "x"}),
        json!({"platform": "a\0", "lineno": 1, "context_line": "x"}),
        json!({"platform": "web:javascript", "filename": "https://a.invalid/\0.js\0",
            "lineno": 1, "colno": 1}),
    ] {
        let event = json!({"$release_id": "\0", "$app_namespace": "\0", "$app_version": "\0",
            "$issue_name": "\0", "$exception_list": [{"type": "E", "value": "v",
                "module": "\0", "stacktrace": {"type": "raw", "frames": [frame]}}]});
        assert!(s.process(&event, Utc::now()).await.is_some(), "{frame}");
    }
}

#[tokio::test]
async fn servers_that_do_not_answer_are_left_alone() {
    let s = setup().await;
    let server = MockServer::start().await;
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(60));
    Mock::given(path("/slow.js"))
        .respond_with(slow)
        .expect(1)
        .mount(&server)
        .await;
    let event = browser(&format!("{}/slow.js", server.uri()), None);
    s.process(&event, Utc::now()).await.unwrap();
    let start = std::time::Instant::now();
    s.process(&event, Utc::now()).await.unwrap();
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn new_issues_get_a_severity() {
    let s = setup().await;
    for (n, (level, given, expected)) in [
        (Some("fatal"), None, json!("critical")),
        (Some("Error"), None, json!("high")),
        (Some("info"), Some("HIGH"), json!("high")),
        (Some("info"), Some("odd"), json!("low")),
        (Some("custom"), None, Value::Null),
        (None, None, Value::Null),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = error(&format!("E{n}"), "x");
        for (key, value) in [("$exception_level", level), ("$issue_severity", given)] {
            if let Some(value) = value {
                event[key] = value.into();
            }
        }
        let done = s.process(&event, Utc::now()).await.unwrap();
        let path = format!("issues/{}", done["$exception_issue_id"].as_str().unwrap());
        let issue = s.ask(Method::GET, &path, Value::Null).await;
        assert_eq!(issue["severity"], expected, "{level:?} {given:?}");
    }
}

#[tokio::test]
async fn an_app_for_android() {
    let s = setup().await;
    const MAPPING: &str = "com.shop.Cart -> a.a:
# {\"id\":\"sourceFile\",\"fileName\":\"Cart.kt\"}
    1:1:void com.shop.Money.add(int):5:5 -> a
    1:1:void pay(int):42 -> a
com.shop.EmptyCart -> a.b:
";
    let id = format!("com.shop@{}+1", Uuid::new_v4());
    let event = json!({"$lib": "posthog-android", "$lib_version": "4.0.0", "$exception_list": [{
        "type": "b", "module": "a", "value": "empty", "stacktrace": {"type": "raw", "frames": [
            {"platform": "java", "module": "android.os.Looper", "function": "loop",
                "filename": "Looper.java", "lineno": 9, "in_app": false, "map_id": id},
            {"platform": "java", "module": "a.a", "function": "a", "filename": "SourceFile",
                "lineno": 1, "in_app": false, "map_id": id}]}}]});
    let before = s.process(&event, Utc::now()).await.unwrap();
    assert_eq!(before["$exception_list"][0]["type"], "b");
    assert_eq!(frame(&before)["resolved"], false);

    let mapping = pack_as(PROGUARD, MAPPING.as_bytes()).unwrap();
    s.upload(&id, mapping, "hash").await;
    let after = s.process(&event, Utc::now()).await.unwrap();
    let exception = &after["$exception_list"][0];
    assert_eq!(
        (&exception["type"], &exception["module"]),
        (&json!("EmptyCart"), &json!("com.shop"))
    );
    let frames = exception["stacktrace"]["frames"].as_array().unwrap();
    let names: Vec<_> = frames
        .iter()
        .map(|f| (f["module"].as_str().unwrap(), f["resolved_name"].as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("android.os.Looper", None),
            ("com.shop.Money", Some("add")),
            ("com.shop.Cart", Some("pay")),
        ]
    );
    assert_eq!(frames[2]["line"], 42);
    assert_eq!(
        (&frames[0]["in_app"], &frames[2]["in_app"]),
        (&json!(false), &json!(true))
    );
}

#[tokio::test]
async fn an_app_with_react_native() {
    let s = setup().await;
    // Position 0 is in vendor.js, 10 in app.js, inside of `pay`.
    let map = json!({"version": 3, "sources": ["node_modules/vendor.js", "src/app.js"],
        "sourcesContent": ["vendor()", "function pay() {}"], "names": [],
        "mappings": "AAAA,UCAA",
        "x_facebook_sources": [[{"names": ["<global>"], "mappings": "AAA"}],
            [{"names": ["pay"], "mappings": "AAA"}]]});
    let event = |chunk: &str, position: u32| {
        json!({"$lib": "posthog-react-native", "$exception_list": [{"type": "Error", "value": "x",
            "stacktrace": {"type": "raw", "frames": [{"platform": "hermes", "function": "a",
                "filename": "main.jsbundle", "lineno": 1, "colno": position, "in_app": true,
                "chunk_id": chunk}]}}]})
    };
    let chunk = Uuid::new_v4().to_string();
    let missing = s.process(&event(&chunk, 12), Utc::now()).await.unwrap();
    assert_eq!(frame(&missing)["resolved"], false);

    let packed = pack_as(HERMES_MAP, map.to_string().as_bytes()).unwrap();
    s.upload(&chunk, packed, "hash").await;
    let own = s.process(&event(&chunk, 12), Utc::now()).await.unwrap();
    let own = frame(&own);
    assert_eq!(own["source"], "src/app.js", "{own}");
    assert_eq!(own["resolved_name"], "pay");
    assert_eq!((&own["line"], &own["in_app"]), (&json!(1), &json!(true)));
    let library = s.process(&event(&chunk, 0), Utc::now()).await.unwrap();
    assert_eq!(frame(&library)["in_app"], false);

    // A map of something else.
    let other = Uuid::new_v4().to_string();
    let packed = pack_as(HERMES_MAP, MAP.as_bytes()).unwrap();
    s.upload(&other, packed, "hash").await;
    let wrong = s.process(&event(&other, 12), Utc::now()).await.unwrap();
    assert_eq!(
        frame(&wrong)["resolve_failure"],
        "The source map is not from Hermes"
    );
}

/// As `posthog-cli` packs a program with its source.
fn program(data: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let options = zip::write::SimpleFileOptions::default();
    let manifest = json!({"version": 1, "files": {"/src/shop/shop.c": "__source/0",
        "/src/other.c": "__source/missing"}});
    for (name, data) in [
        ("dwarf", data),
        ("__source/manifest.json", manifest.to_string().as_bytes()),
        ("__source/0", include_bytes!("../tests/symbols/shop.c")),
    ] {
        archive.start_file(name, options).unwrap();
        archive.write_all(data).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

#[tokio::test]
async fn an_app_for_ios() {
    let s = setup().await;
    let archive = program(include_bytes!("../tests/symbols/shop.macho"));
    // Old versions of posthog-cli did not pack the archive.
    for (id, file) in [
        (
            "4C4C4435-5555-3144-A1BD-6E8AEB8DBC48",
            pack_as(DSYM, &archive).unwrap(),
        ),
        ("0C4C4435-5555-3144-A1BD-6E8AEB8DBC48", archive),
    ] {
        s.upload(id, file, id).await;
        let event = |base: u64| {
            let address = |offset: u64| format!("0x{:x}", base + offset);
            let frame = |offset: u64| {
                json!({"platform": "apple", "module": "Shop", "in_app": true,
                    "instruction_addr": address(offset), "image_addr": address(0)})
            };
            json!({"$lib": "posthog-ios", "$debug_images": [{"debug_id": id, "type": "macho",
                    "image_addr": address(0), "image_size": 0x8000, "arch": "arm64"}],
                "$exception_list": [{"type": "EXC_ARITHMETIC", "value": "x", "stacktrace":
                    {"type": "raw", "frames": [frame(0x364), frame(0x340), frame(0x7000),
                        {"platform": "apple", "module": "UIKitCore", "in_app": true,
                            "instruction_addr": "0x19000100", "image_addr": "0x19000000"}]}}]})
        };
        let done = s.process(&event(0x1_0000_0000), Utc::now()).await.unwrap();
        let frames = &done["$exception_list"][0]["stacktrace"]["frames"];
        let frames = frames.as_array().unwrap();
        let shown: Vec<_> = frames
            .iter()
            .map(|frame| (frame["resolved_name"].clone(), frame["line"].clone()))
            .collect();
        let expected = json!([
            ["shop", 17],
            ["cart", 10],
            ["price", 5],
            [null, null],
            [null, null]
        ]);
        assert_eq!(json!(shown), expected, "{frames:#?}");
        assert_eq!(frames[1]["source"], "shop.c");
        assert_eq!(frames[1]["lang"], "c");
        assert_eq!(
            frames[3]["resolve_failure"],
            "The symbols do not have this address"
        );
        assert_eq!(frames[4]["in_app"], false);
        let ids = json!({"raw_ids": [frames[2]["raw_id"]]});
        let code = s.ask(Method::POST, "stack_frames/batch_get", ids).await;
        let line = &code["results"][0]["context"]["line"]["line"];
        assert_eq!(line, "  total = total / item;");
        // In the next run it is at another place in memory, and the same issue.
        let next = s.process(&event(0x2_0000_0000), Utc::now()).await.unwrap();
        assert_eq!(next["$exception_issue_id"], done["$exception_issue_id"]);
        let again = &next["$exception_list"][0]["stacktrace"]["frames"];
        assert_eq!(again[2]["raw_id"], frames[2]["raw_id"]);
    }
}

/// Anybody can send these. Written out, each has a million letters.
#[tokio::test]
async fn names_that_refer_to_themselves() {
    let s = setup().await;
    let bomb = "_RINvC1a1bTETB7_B7_ETB9_B9_ETBh_Bh_ETBp_Bp_ETBx_Bx_ETBF_BF_ETBN_BN_ETBV_BV_\
        ETB13_B13_ETB1b_B1b_ETB1l_B1l_ETB1v_B1v_ETB1F_B1F_ETB1P_B1P_ETB1Z_B1Z_ETB29_B29_ETB2j_\
        B2j_ETB2t_B2t_ETB2D_B2D_ETB2N_B2N_EE";
    for (name, expected) in [
        (bomb, bomb),
        ("_RNvC1a1b", "a::b"),
        ("_ZN4shop4cart17h0123456789abcdefE", "shop::cart"),
        // Of C++. Reading this one would take longer than anybody lives.
        (
            &format!("_Z1fI1a{}", "S_I".repeat(40)),
            &format!("_Z1fI1a{}", "S_I".repeat(40)),
        ),
        ("_ZN4shop4cartEv", "_ZN4shop4cartEv"),
        ("?run@shop@@YAXXZ", "?run@shop@@YAXXZ"),
    ] {
        let frame = json!({"platform": "rust", "function": name, "instruction_addr": "0x10"});
        let event = json!({"$exception_list": [{"type": "E", "value": "v",
            "stacktrace": {"type": "raw", "frames": vec![frame; 1500]}}]});
        let start = std::time::Instant::now();
        let done = s.process(&event, Utc::now()).await.unwrap();
        assert!(start.elapsed() < Duration::from_secs(10), "{name}");
        assert!(done.to_string().len() < 3_000_000, "{name}");
        let frames = &done["$exception_list"][0]["stacktrace"]["frames"];
        assert_eq!(frames[0]["resolved_name"], expected);
        assert_eq!(frames[1400]["resolved_name"], name);
    }
}

/// Little from outside must not become much.
#[tokio::test]
async fn many_small_frames() {
    let s = setup().await;
    let event = |frames: Vec<Value>| {
        json!({"$exception_list": [{"type": "E", "value": "v",
            "stacktrace": {"type": "raw", "frames": frames}}]})
    };
    let mut frames = vec![json!({}); 100_000];
    frames[0] = json!({"platform": "custom", "function": "first"});
    frames[99_999] = json!({"platform": "custom", "function": "last"});
    let done = s.process(&event(frames), Utc::now()).await.unwrap();
    assert!(done.to_string().len() < 2_000_000);
    assert!(
        done["$cymbal_errors"][0]
            .as_str()
            .unwrap()
            .contains("too long")
    );
    let kept = done["$exception_list"][0]["stacktrace"]["frames"].as_array();
    let kept = kept.unwrap();
    assert_eq!(kept.len(), 2000);
    assert_eq!(kept[0]["mangled_name"], "first");
    assert_eq!(kept[1999]["mangled_name"], "last");

    // Too many even to read them.
    let huge = event(vec![json!({}); 300_000]);
    let mut done = s.process(&huge, Utc::now()).await.unwrap();
    let errors = done.as_object_mut().unwrap().remove("$cymbal_errors");
    let errors = errors.unwrap();
    assert!(errors[0].as_str().unwrap().contains("too many values"));
    assert!(done == huge);

    let list = json!({"$exception_list": vec![json!({"type": "E"}); 100_000]});
    let done = s.process(&list, Utc::now()).await.unwrap();
    assert_eq!(done["$exception_list"].as_array().unwrap().len(), 100);

    // Each is within the limit of one event.
    let item = |event: &Value| Item {
        uuid: Uuid::new_v4(),
        timestamp: Utc::now(),
        is_historical: false,
        patience: Patience::Here,
        properties: event.to_string(),
    };
    let many: Vec<Item> = (0..100)
        .map(|_| item(&event(vec![json!({}); 1000])))
        .collect();
    let outcomes = s.processor.process(s.team.id, &many).await.unwrap();
    let texts = outcomes.iter().map(|outcome| match outcome {
        Outcome::Stored(text) => text,
        _ => panic!("every event is stored"),
    });
    let (done, late): (Vec<_>, Vec<_>) =
        texts.partition(|text| text.contains("$exception_issue_id"));
    assert_eq!(done.len(), 59);
    // Even without names they are too long for what they were.
    assert!(
        done.iter()
            .all(|text| text.len() < 5000 && text.contains("as it came"))
    );
    assert!(
        late.iter()
            .all(|text| text.len() < 5000 && text.contains("same time"))
    );
}

/// An event of 1 MB can need 100 MB as values, and several copies of it.
#[tokio::test]
async fn an_exception_with_too_many_values_is_stored_as_it_came() {
    let s = setup().await;
    let item = |values: usize| {
        let values = vec![r#"{"":1}"#; values].join(",");
        let frame =
            format!(r#"{{"platform":"python","function":"f","code_variables":[{values}]}}"#);
        Item {
            uuid: Uuid::new_v4(),
            timestamp: Utc::now(),
            is_historical: false,
            patience: Patience::Here,
            properties: format!(
                r#"{{"$exception_list":[{{"type":"E","stacktrace":{{"type":"raw","frames":[{frame}]}}}}]}}"#
            ),
        }
    };
    let items = [item(1), item(140_000), item(2)];
    assert!(items[1].properties.len() < 1_000_000);
    let outcomes = s.processor.process(s.team.id, &items).await.unwrap();
    let texts = outcomes.iter().map(|outcome| match outcome {
        Outcome::Stored(text) => text,
        _ => panic!("every event is stored"),
    });
    let texts: Vec<_> = texts.collect();
    assert!(texts[1].contains("too many values"));
    assert!(texts[1].len() >= items[1].properties.len());
    for text in [texts[0], texts[2]] {
        assert!(text.contains("$exception_issue_id") && !text.contains("too many values"));
    }
}

/// Also what nobody has thought of holds the others for a moment only, and once.
#[tokio::test]
async fn an_exception_that_does_not_end() {
    let mut s = setup().await;
    let values = ["one", "takes too long", "two", "ends its thread", "three"];
    let items: Vec<Item> = values
        .iter()
        .map(|value| Item {
            uuid: Uuid::new_v4(),
            timestamp: Utc::now(),
            is_historical: false,
            patience: Patience::Here,
            properties: json!({"$exception_list": [{"type": "E", "value": value}]}).to_string(),
        })
        .collect();
    let check = async |s: &Setup, bad: &str| {
        let start = std::time::Instant::now();
        let outcomes = s.processor.process(s.team.id, &items).await.unwrap();
        for (n, outcome) in outcomes.iter().enumerate() {
            let Outcome::Stored(text) = outcome else {
                panic!("every event is stored");
            };
            assert!(text.contains(values[n]), "{text}");
            assert_eq!(text.contains("$exception_issue_id"), n % 2 == 0, "{text}");
            assert_eq!(text.contains(bad), n % 2 == 1, "{text}");
        }
        start.elapsed()
    };
    assert!(check(&s, "not work on it in time").await < Duration::from_secs(8));
    let count = async |s: &Setup| -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM error_attempts WHERE team_id = $1")
            .bind(s.team.id)
            .fetch_one(&s.context.postgres)
            .await
            .unwrap()
    };
    assert_eq!(count(&s).await, 2);

    // As if the server had ended with the same batch, once and then again.
    for tries in [1, 5] {
        sqlx::query(
            "INSERT INTO error_attempts (team_id, event, is_batch, tries) VALUES ($1, $2, true, $3)",
        )
        .bind(s.team.id)
        .bind(items[0].uuid)
        .bind(tries)
        .execute(&s.context.postgres)
        .await
        .unwrap();
        // Of another start.
        s.processor = Processor::new(s.context.clone());
        let time = check(&s, "the server ended while").await;
        assert!(time < Duration::from_secs(1), "{time:?}");
        assert_eq!(count(&s).await, 2);
    }
}

/// A thread that hangs must not keep the server from ending.
#[test]
fn the_server_ends_with_an_exception_that_hangs() {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    let runtime = builder.worker_threads(2).enable_all().build().unwrap();
    let error = |value: &str| json!({"$exception_list": [{"type": "E", "value": value}]});
    let done = runtime.block_on(async {
        let s = setup().await;
        let hung = s.process(&error("never ends"), Utc::now()).await.unwrap();
        let next = s.process(&error("fine"), Utc::now()).await.unwrap();
        (hung, next)
    });
    assert!(
        done.0["$cymbal_errors"][0]
            .as_str()
            .unwrap()
            .contains("in time")
    );
    assert!(done.1["$exception_issue_id"].is_string());
    let start = std::time::Instant::now();
    drop(runtime);
    assert!(start.elapsed() < Duration::from_secs(1));
}

/// The id of an image and what a map says are in every frame that uses them.
#[tokio::test]
async fn long_names_for_many_frames() {
    let s = setup().await;
    let frame = |column: u32| {
        json!({"platform": "web:javascript", "chunk_id": "long", "function": "t",
            "filename": "https://a.test/a.js", "lineno": 1, "colno": column})
    };
    let map = json!({"version": 3, "sources": ["s".repeat(3 << 20)], "names": [],
        "sourcesContent": [format!("{}\n", "x".repeat(400)).repeat(40)],
        "mappings": "AAoBA"});
    let packed = pack("a()", &map.to_string()).unwrap();
    s.upload("long", packed, "long").await;
    let event = |from: u32| {
        json!({"$exception_list": [{"type": "E", "value": "v", "stacktrace": {"type": "raw",
            "frames": (from..from + 1900).map(frame).collect::<Vec<_>>()}}]})
    };
    let item = |event: Value| Item {
        uuid: Uuid::new_v4(),
        timestamp: Utc::now(),
        is_historical: false,
        patience: Patience::Here,
        properties: event.to_string(),
    };
    let many: Vec<Item> = (0..8).map(|n| item(event(1 + n * 1900))).collect();
    let start = std::time::Instant::now();
    let outcomes = s.processor.process(s.team.id, &many).await.unwrap();
    let texts: Vec<_> = outcomes
        .iter()
        .map(|outcome| match outcome {
            Outcome::Stored(text) => text.as_str(),
            _ => panic!("every event is stored"),
        })
        .collect();
    // However it gets long.
    for (item, text) in many.iter().zip(&texts) {
        assert!(text.len() <= (64 << 10) + 20 * item.properties.len());
        // It failed twice on one slow machine, and nobody knows why. So it says what it can.
        let properties: Value = serde_json::from_str(text).unwrap();
        assert!(
            properties["$exception_issue_id"].is_string(),
            "{} after {:?}",
            properties["$cymbal_errors"],
            start.elapsed()
        );
    }
    assert!(texts[0].contains(&"s".repeat(4096)));
    assert!(texts[0].contains("Too many frames"));

    // One byte of the map is six in the event.
    let map = json!({"version": 3, "sources": ["\u{1}".repeat(5000)], "names": [],
        "sourcesContent": ["a()"], "mappings": "AAAA"});
    let packed = pack("a()", &map.to_string()).unwrap();
    s.upload("odd", packed, "odd").await;
    let mut event = event(1);
    for frame in event["$exception_list"][0]["stacktrace"]["frames"]
        .as_array_mut()
        .unwrap()
    {
        frame["chunk_id"] = "odd".into();
    }
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert!(
        done["$cymbal_errors"][0]
            .as_str()
            .unwrap()
            .contains("as it came")
    );
    assert_eq!(done["$exception_list"], event["$exception_list"]);
    assert!(done["$exception_issue_id"].is_string());

    let native = json!({"platform": "native", "function": "f", "instruction_addr": "0x5010",
        "image_addr": "0x5000"});
    let event = json!({"$debug_images": [{"debug_id": "i".repeat(900_000), "image_addr": "0x5000"}],
        "$exception_list": [{"type": "E", "value": "v", "stacktrace": {"type": "raw",
            "frames": vec![native; 1900]}}]});
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert!(done.to_string().len() < 4_000_000);
}

#[tokio::test]
async fn native_code() {
    let s = setup().await;
    let file = program(include_bytes!("../tests/symbols/shop.elf"));
    s.upload("elf", pack_as(ELF, &file).unwrap(), "elf").await;
    s.upload("bad", pack_as(ELF, b"PK no archive").unwrap(), "bad")
        .await;
    let names = async |image: &str, address: &str| {
        let sent = |name: &str, inline: bool| {
            json!({"platform": "native", "lang": "rust", "function": name, "inline": inline,
                "instruction_addr": address, "image_addr": "0x5000", "lineno": 1})
        };
        let event = json!({"$debug_images": [{"debug_id": image, "image_addr": "0x5000"}],
            "$exception_list": [{"type": "Panic", "value": "x", "stacktrace": {"type": "raw",
                "frames": [sent("sent", false), sent("part", true),
                    {"platform": "native", "function": "bare"}]}}]});
        let done = s.process(&event, Utc::now()).await.unwrap();
        let frames = done["$exception_list"][0]["stacktrace"]["frames"].clone();
        let frames = frames.as_array().unwrap().iter();
        let names = frames.map(|frame| frame["resolved_name"].as_str().unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    // The symbols name both functions, so the parts from the SDK are not needed.
    assert_eq!(names("elf", "0x63ef").await, ["cart", "price", "bare"]);
    // They name only one here.
    assert_eq!(names("elf", "0x6412").await, ["shop", "part", "bare"]);
    let failure = async || -> Option<String> {
        sqlx::query_scalar(
            "SELECT failure_reason FROM error_symbol_sets WHERE team_id = $1 AND ref = 'bad'",
        )
        .bind(s.team.id)
        .fetch_one(&s.context.postgres)
        .await
        .unwrap()
    };
    assert_eq!(failure().await, None);
    for (image, address) in [("elf", "0xffff"), ("bad", "0x63ef"), ("none", "0x63ef")] {
        assert_eq!(
            names(image, address).await,
            ["sent", "part", "bare"],
            "{image}"
        );
    }
    // It is not read with each exception.
    assert!(failure().await.unwrap().contains("cannot be read"));
    assert_eq!(names("bad", "0x63ef").await, ["sent", "part", "bare"]);
}

#[tokio::test]
async fn uploads_that_conflict() {
    let s = setup().await;
    let (a, b) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    s.upload(&a, pack(SCRIPT, MAP).unwrap(), "one").await;
    let sets = |hash: &str| json!([{"chunk_id": a, "content_hash": hash}, {"chunk_id": b, "content_hash": "new"}]);
    let check = "symbol_sets/bulk_check_upload";
    let same = s
        .ask(Method::POST, check, json!({"symbol_sets": sets("one")}))
        .await;
    assert_eq!(same["chunk_ids_to_upload"], json!([b]));
    let changed = json!({"symbol_sets": sets("two")});
    assert_eq!(s.refused(check, changed).await, "content_hash_mismatch");
    let keep = json!({"symbol_sets": sets("two"), "skip_on_conflict": true});
    let keep = s.ask(Method::POST, check, keep).await;
    assert_eq!(keep["chunk_ids_to_upload"], json!([b]));
    let replace = json!({"symbol_sets": sets("two"), "force": true});
    let replace = s.ask(Method::POST, check, replace).await;
    assert_eq!(replace["chunk_ids_to_upload"], json!([a, b]));

    // Finished without a file, unknown, and with a release that is not there.
    let start = "symbol_sets/bulk_start_upload";
    let one = json!({"symbol_sets": [{"chunk_id": b}]});
    let started = s.ask(Method::POST, start, one).await;
    let id = started["id_map"][&b]["symbol_set_id"].as_str().unwrap();
    let finish = "symbol_sets/bulk_finish_upload";
    let empty = json!({"content_hashes": {id: "x"}});
    assert_eq!(s.refused(finish, empty).await, "file_not_found");
    let unknown = json!({"content_hashes": {Uuid::new_v4().to_string(): "x"}});
    assert_eq!(s.refused(finish, unknown).await, "symbol_set_not_found");
    let release = json!({"symbol_sets": [{"chunk_id": b, "release_id": Uuid::new_v4()}]});
    assert_eq!(s.refused(start, release).await, "invalid_release_id");
    let twice = json!({"symbol_sets": [{"chunk_id": b}, {"chunk_id": b}]});
    assert_eq!(s.refused(start, twice).await, "invalid_chunk_ids");
    let large = json!({"symbol_sets": [{"chunk_id": b, "content_length": 200 << 20}]});
    assert_eq!(s.refused(start, large).await, "file_too_large");

    // The form of older versions.
    let url = started["id_map"][&b]["presigned_url"]["url"]
        .as_str()
        .unwrap();
    let form = "--x\r\ncontent-disposition: form-data; name=\"file\"; filename=\"file\"\r\n\r\n\
        data\r\n--x--\r\n";
    let post = Request::post(url).header(header::CONTENT_TYPE, "multipart/form-data; boundary=x");
    assert_eq!(
        s.send(post.body(Body::from(form)).unwrap()).await.status,
        204
    );
    s.ask(Method::POST, finish, json!({"content_hashes": {id: "x"}}))
        .await;
    // Too late.
    let put = Request::put(url).body(Body::from("other")).unwrap();
    assert_eq!(s.send(put).await.status, 409);
}

#[tokio::test]
async fn releases() {
    let s = setup().await;
    let hash = "a1b2";
    let path = format!("releases/hash/{hash}");
    let caller = s.team.id.0.to_string();
    let missing = s.request(Method::GET, &path, &caller, Value::Null).await;
    assert_eq!(missing.status, 404);
    let new = json!({"hash_id": hash, "version": "1.0", "project": "shop",
        "metadata": {"git": {"branch": "main"}}});
    let made = s.ask(Method::POST, "releases", new.clone()).await;
    assert_eq!(s.ask(Method::GET, &path, Value::Null).await, made);
    assert_eq!(s.refused("releases", new).await, "release_hash_in_use");
    let list = s
        .ask(Method::GET, "releases?project=shop", Value::Null)
        .await;
    assert_eq!(list["count"], 1);

    let chunk = Uuid::new_v4().to_string();
    s.upload(&chunk, pack(SCRIPT, MAP).unwrap(), "one").await;
    let bind = json!({"symbol_sets": [{"chunk_id": chunk, "content_hash": "one",
        "release_id": made["id"]}]});
    let started = s
        .ask(Method::POST, "symbol_sets/bulk_start_upload", bind)
        .await;
    assert_eq!(started["id_map"], json!({}));
    let sets = s
        .ask(Method::GET, "symbol_sets?search=SHOP", Value::Null)
        .await;
    assert_eq!(sets["results"][0]["release_version"], "1.0");
}

#[tokio::test]
async fn the_release_of_an_exception() {
    let s = setup().await;
    let new = |hash: &str, version: &str| {
        json!({"hash_id": hash, "version": version, "project": "shop",
            "metadata": {"git": {"commit_id": "c1", "remote_url": "https://u:p@git.test/o/r"}}})
    };
    let made = s.ask(Method::POST, "releases", new("h1", "1.0+7")).await;
    let mut event = python("buy");
    event["$release_id"] = made["id"].clone();
    let done = s.process(&event, Utc::now()).await.unwrap();
    let release = &done["$exception_release"];
    assert_eq!(release["id"], made["id"]);
    assert_eq!(release["version"], "1.0+7");
    let git = json!({"commit_id": "c1", "remote_url": "https://git.test/o/r"});
    assert_eq!(release["metadata"]["git"], git);
    assert_eq!(done["$app_namespace"], "shop");
    assert_eq!(done["$app_version"], "1.0");
    assert_eq!(done["$app_build"], "7");

    // From the properties of a mobile app, whose own values stay.
    let hash = crate::releases::hash("com.shop", Some("2.0"), Some("8")).unwrap();
    let mobile = s.ask(Method::POST, "releases", new(&hash, "2.0+8")).await;
    let mut event = python("buy");
    event["$app_namespace"] = "com.shop".into();
    event["$app_version"] = "2.0".into();
    event["$app_build"] = 8.into();
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert_eq!(done["$exception_release"]["id"], mobile["id"]);
    assert_eq!(done["$app_namespace"], "com.shop");
    assert_eq!(done["$app_build"], 8);

    // From the source map.
    let chunk = Uuid::new_v4().to_string();
    s.upload(&chunk, pack(SCRIPT, MAP).unwrap(), "h").await;
    let change = "UPDATE error_symbol_sets SET release_id = $2::uuid WHERE team_id = $1";
    sqlx::query(change)
        .bind(s.team.id)
        .bind(made["id"].as_str().unwrap())
        .execute(&s.context.postgres)
        .await
        .unwrap();
    let event = browser("https://shop.test/bundle.js", Some(&chunk));
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert_eq!(done["$exception_release"]["id"], made["id"]);

    // Of nobody, and of another project.
    let mut event = python("buy");
    event["$release_id"] = Uuid::new_v4().to_string().into();
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert!(done.get("$exception_release").is_none());
    sqlx::query("UPDATE error_releases SET team_id = $1 WHERE id = $2::uuid")
        .bind(s.other.id)
        .bind(made["id"].as_str().unwrap())
        .execute(&s.context.postgres)
        .await
        .unwrap();
    event["$release_id"] = made["id"].clone();
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert!(done.get("$exception_release").is_none());
}

#[tokio::test]
async fn source_maps_from_the_web() {
    let s = setup().await;
    let server = MockServer::start().await;
    let serve = async |name: &str, text: String| {
        let answer = ResponseTemplate::new(200).set_body_string(text);
        Mock::given(path(name))
            .respond_with(answer)
            .expect(1)
            .mount(&server)
            .await;
    };
    serve("/a.js", format!("{SCRIPT}\n//# sourceMappingURL=a.js.map")).await;
    serve("/a.js.map", MAP.to_owned()).await;
    serve("/plain.js", SCRIPT.to_owned()).await;
    for _ in 0..2 {
        let event = browser(&format!("{}/a.js", server.uri()), None);
        let event = s.process(&event, Utc::now()).await.unwrap();
        assert_eq!(frame(&event)["source"], "src/app.js", "{event}");
        // Short lines are probably written by a person.
        let event = browser(&format!("{}/plain.js", server.uri()), None);
        let event = s.process(&event, Utc::now()).await.unwrap();
        assert_eq!(frame(&event)["resolved"], true);
        assert_eq!(frame(&event)["resolved_name"], "t");
    }
}

/// PostHog makes other fingerprints for them than for scripts as they were written, and an
/// issue that was copied from there has to go on. The second time the failure is known.
#[tokio::test]
async fn a_script_that_cannot_be_read_is_not_plain() {
    let s = setup().await;
    let server = MockServer::start().await;
    let serve = async |name: &str, text: &str| {
        let answer = ResponseTemplate::new(200).set_body_string(text);
        let mock = Mock::given(path(name)).respond_with(answer);
        mock.mount(&server).await;
    };
    serve("/lost.js", "t()\n//# sourceMappingURL=gone.js.map").await;
    serve("/wrong.js", "t()\n//# sourceMappingURL=wrong.js.map").await;
    serve("/wrong.js.map", "not a map").await;
    // Its map is only found by its name.
    serve("/quiet.js", SCRIPT).await;
    serve("/quiet.js.map", MAP).await;
    for _ in 0..2 {
        for name in ["none.js", "lost.js", "wrong.js"] {
            let event = browser(&format!("{}/{name}", server.uri()), None);
            let event = s.process(&event, Utc::now()).await.unwrap();
            assert_eq!(frame(&event)["resolved"], false, "{name}: {event}");
            assert!(frame(&event)["resolved_name"].is_null());
            assert_eq!(event["$exception_functions"], json!([]));
        }
        let event = browser(&format!("{}/quiet.js", server.uri()), None);
        let event = s.process(&event, Utc::now()).await.unwrap();
        assert_eq!(frame(&event)["source"], "src/app.js", "{event}");
    }
}

/// The fingerprints are what a real PostHog made of the same frames, and what the copy of a
/// project puts here. A new exception belongs to the old issue.
#[tokio::test]
async fn copied_issues_of_scripts_go_on() {
    let s = setup().await;
    let server = MockServer::start().await;
    let serve = async |name: &str, text: String| {
        let answer = ResponseTemplate::new(200).set_body_string(text);
        let mock = Mock::given(path(name)).respond_with(answer);
        mock.mount(&server).await;
    };
    serve("/a.js", format!("{SCRIPT}\n//# sourceMappingURL=a.js.map")).await;
    serve("/a.js.map", MAP.to_owned()).await;
    let copied = async |fingerprint: &str| -> String {
        let id = Uuid::new_v4();
        for sql in [
            "INSERT INTO error_issues (id, team_id, name, status, first_seen) \
             SELECT $2, $1, $3, 'active', now() - interval '90 days'",
            "INSERT INTO error_fingerprints (team_id, issue_id, fingerprint, first_seen) \
             VALUES ($1, $2, $3, now() - interval '90 days')",
        ] {
            let query = sqlx::query(sql).bind(s.team.id).bind(id).bind(fingerprint);
            query.execute(&s.context.postgres).await.unwrap();
        }
        id.to_string()
    };
    let shop = |file: &str| format!("https://shop.example.invalid/static/{file}");
    let click = |file: &str, function: &str, line: u32| {
        let mut event = browser(&shop(file), None);
        let frame = &mut event["$exception_list"][0]["stacktrace"]["frames"][0];
        frame["function"] = function.into();
        frame["lineno"] = line.into();
        frame["colno"] = 7.into();
        event
    };
    let mut two = click("app.js", "click", 1);
    let second = frame(&click("vendor.js", "render", 40)).clone();
    let frames = &mut two["$exception_list"][0]["stacktrace"]["frames"];
    frames.as_array_mut().unwrap().push(second);
    // With a map it is the kind, the name of the file and the name of the function.
    let event = browser(&format!("{}/a.js", server.uri()), None);
    let mapped = s.process(&event, Utc::now()).await.unwrap();
    let name = frame(&mapped)["resolved_name"].as_str().unwrap();
    let mapped = crate::stack::hex(&<sha2::Sha512 as sha2::Digest>::digest(format!(
        "TypeErrorapp.js{name}"
    )));
    for (event, fingerprint) in [
        (
            two,
            "b278b1edb9ce7f5818e3473f779b92939b833a122a1e4043a2e61e25df49edc8\
             7450d8a15825537054384e31d0ec77d7f40eb1028c0135495e0cd05ac90e475a",
        ),
        (
            click("app.js", "?", 3),
            "92987d178efcef0f2644111431ef82dfa29940c8cc5f9418fa0fa52812a2fc36\
             1378412fa94ebc694da4cd6142e28b161dbe23a0f0d0f530a2c626e5f148f6e0",
        ),
    ] {
        let issue = copied(fingerprint).await;
        let done = s.process(&event, Utc::now()).await.unwrap();
        assert_eq!(done["$exception_issue_id"], issue, "{done}");
    }
    // The first call made an issue with this fingerprint.
    sqlx::query("DELETE FROM error_issues WHERE team_id = $1")
        .bind(s.team.id)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    let issue = copied(&mapped).await;
    let event = browser(&format!("{}/a.js", server.uri()), None);
    let done = s.process(&event, Utc::now()).await.unwrap();
    assert_eq!(done["$exception_issue_id"], issue, "{done}");
}

/// The others go on while a map is loaded.
#[tokio::test]
async fn exceptions_wait_for_their_maps() {
    let s = setup().await;
    let server = MockServer::start().await;
    for (name, text) in [
        ("/a.js", format!("{SCRIPT}\n//# sourceMappingURL=a.js.map")),
        ("/a.js.map", MAP.to_owned()),
    ] {
        let answer = ResponseTemplate::new(200).set_body_string(text);
        let slow = answer.set_delay(Duration::from_secs(1));
        Mock::given(path(name))
            .respond_with(slow)
            .expect(1)
            .mount(&server)
            .await;
    }
    let script = browser(&format!("{}/a.js", server.uri()), None);
    let item = |event: &Value, patience: Patience| Item {
        uuid: Uuid::now_v7(),
        timestamp: Utc::now(),
        is_historical: false,
        properties: event.to_string(),
        patience,
    };
    let issues = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM error_issues WHERE team_id = $1")
            .bind(s.team.id)
            .fetch_one(&s.context.postgres)
            .await
            .unwrap()
    };
    let items = [
        item(&script, Patience::Later),
        item(&error("Other", "x"), Patience::Later),
    ];
    for _ in 0..2 {
        let start = std::time::Instant::now();
        let outcomes = s.processor.process(s.team.id, &items).await.unwrap();
        assert!(start.elapsed() < Duration::from_millis(900));
        assert!(matches!(
            outcomes[..],
            [Outcome::Waiting, Outcome::Stored(_)]
        ));
        assert_eq!(issues().await, 1);
        assert!(s.processor.is_loading(s.team.id) && !s.processor.is_loading(s.other.id));
    }
    // One that cannot wait any more.
    let over = [item(&script, Patience::Over)];
    let over = s.processor.process(s.team.id, &over).await.unwrap();
    let Outcome::Stored(over) = &over[0] else {
        panic!("it is stored");
    };
    assert!(over.contains("did not arrive in time") && over.contains("$exception_issue_id"));

    while s.processor.is_loading(s.team.id) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let outcomes = s.processor.process(s.team.id, &items).await.unwrap();
    let Outcome::Stored(done) = &outcomes[0] else {
        panic!("its map is there");
    };
    assert!(done.contains("src/app.js"), "{done}");
    // One message for each issue: with the map, without it, and the other one, which came
    // three times.
    assert_eq!(names(&s.messages()), ["created"; 3]);
}

#[tokio::test]
async fn resolved_and_suppressed_issues() {
    let s = setup().await;
    let now = Utc::now();
    let event = s.process(&python("buy"), now).await.unwrap();
    let path = format!("issues/{}", event["$exception_issue_id"].as_str().unwrap());
    let set = async |status: &str| {
        let issue = s
            .ask(Method::PATCH, &path, json!({ "status": status }))
            .await;
        assert_eq!(issue["status"], status);
        assert_eq!(issue["resolved_at"].is_string(), status == "resolved");
    };
    let status = async || s.ask(Method::GET, &path, Value::Null).await["status"].clone();
    set("resolved").await;
    // From before.
    s.process(&python("buy"), now - TimeDelta::minutes(5))
        .await
        .unwrap();
    assert_eq!(status().await, "resolved");
    s.process(&python("buy"), Utc::now()).await.unwrap();
    assert_eq!(status().await, "active");
    set("suppressed").await;
    assert!(s.process(&python("buy"), Utc::now()).await.is_none());
    assert_eq!(status().await, "suppressed");
}

/// The rest is not told.
fn names(messages: &[(String, Value)]) -> Vec<&str> {
    messages.iter().map(|(name, _)| name.as_str()).collect()
}

#[tokio::test]
async fn messages_about_issues() {
    let s = setup().await;
    let at = Utc::now() - TimeDelta::minutes(1);
    let event = s.process(&python("buy"), at).await.unwrap();
    s.process(&python("buy"), at).await.unwrap();
    let messages = s.messages();
    assert_eq!(names(&messages), ["created"]);
    let message = &messages[0].1;
    let id = event["$exception_issue_id"].as_str().unwrap();
    assert_eq!(message["distinct_id"], id);
    assert!(message["uuid"].is_string());
    let properties = &message["properties"];
    assert_eq!(properties["name"], "ValueError");
    assert_eq!(properties["description"], "bad");
    assert_eq!(properties["status"], "Active");
    assert_eq!(properties["fingerprint"], event["$exception_fingerprint"]);
    let seen: DateTime<Utc> =
        serde_json::from_value(properties["exception_timestamp"].clone()).unwrap();
    assert_eq!(seen.timestamp_micros(), at.timestamp_micros());

    // Old exceptions that somebody brings in make issues without a word.
    let mut long = python("old");
    long["$issue_description"] = "x".repeat(20_000).into();
    let old = Item {
        uuid: Uuid::now_v7(),
        timestamp: at,
        is_historical: true,
        patience: Patience::Here,
        properties: long.to_string(),
    };
    let done = s.processor.process(s.team.id, &[old]).await.unwrap();
    assert!(matches!(done[0], Outcome::Stored(_)));
    assert!(s.messages().is_empty());
    // One that opens an issue again does it without a word too.
    let old: Uuid = sqlx::query_scalar(
        "UPDATE error_issues SET status = 'resolved', resolved_at = now() - interval '1 hour' \
         WHERE team_id = $1 AND length(description) = 255 RETURNING id",
    )
    .bind(s.team.id)
    .fetch_one(&s.context.postgres)
    .await
    .unwrap();
    let again = Item {
        uuid: Uuid::now_v7(),
        timestamp: at,
        is_historical: true,
        patience: Patience::Here,
        properties: python("old").to_string(),
    };
    s.processor.process(s.team.id, &[again]).await.unwrap();
    let old = s
        .ask(Method::GET, &format!("issues/{old}"), Value::Null)
        .await;
    assert_eq!(old["status"], "active");
    assert!(s.messages().is_empty());
    let kept: i32 =
        sqlx::query_scalar("SELECT max(length(description)) FROM error_issues WHERE team_id = $1")
            .bind(s.team.id)
            .fetch_one(&s.context.postgres)
            .await
            .unwrap();
    assert_eq!(kept, 255);

    let path = format!("issues/{id}");
    let set = async |status: &str| {
        s.ask(Method::PATCH, &path, json!({ "status": status }))
            .await;
    };
    set("resolved").await;
    assert!(s.messages().is_empty());
    s.process(&python("buy"), Utc::now()).await.unwrap();
    s.process(&python("buy"), Utc::now()).await.unwrap();
    assert_eq!(names(&s.messages()), ["reopened"]);
    set("resolved").await;
    set("active").await;
    set("active").await;
    let messages = s.messages();
    assert_eq!(names(&messages), ["reopened"]);
    assert!(
        messages[0].1["properties"]
            .get("exception_timestamp")
            .is_none()
    );
}

#[tokio::test]
async fn spikes() {
    let s = setup().await;
    let config = "spike_detection_config";
    let settings = s.ask(Method::GET, config, Value::Null).await;
    let default = json!({"multiplier": 10, "threshold": 500, "snooze_duration_minutes": 10});
    assert_eq!(settings, default);
    let owner = s.team.id.0.to_string();
    let wrong = json!({"threshold": 0});
    let wrong = s.request(Method::PATCH, config, &owner, wrong).await;
    assert_eq!(
        (wrong.status, wrong.body["attr"].clone()),
        (StatusCode::BAD_REQUEST, json!("threshold"))
    );
    let stranger = s.other.id.0.to_string();
    let stranger = s.request(Method::GET, config, &stranger, Value::Null).await;
    assert_eq!(stranger.status, 404);
    let change = json!({"multiplier": 2, "threshold": 4});
    let settings = s.ask(Method::PATCH, config, change).await;
    assert_eq!(settings["threshold"], 4);

    let now = Utc::now();
    let ago = |minutes: i64| now - TimeDelta::minutes(minutes);
    // One comes as often as always, the other suddenly comes more often.
    for n in 0..5 {
        s.capture(python("usual"), n, ago(1)).await.unwrap();
        s.capture(python("usual"), n, ago(8)).await.unwrap();
        s.capture(python("sudden"), n, ago(1)).await.unwrap();
    }
    let sudden = s.capture(python("sudden"), 9, ago(8)).await.unwrap();
    // Three, each of them stored twice, as after a power cut.
    for n in 0..3 {
        s.capture(python("doubled"), n, ago(1)).await.unwrap();
    }
    let again = "INSERT INTO events SELECT * FROM events \
        WHERE team_id = {team:Int64} AND properties LIKE '%doubled%'";
    let again = s
        .context
        .clickhouse
        .statement(again)
        .param("team", s.team.id);
    let again = again.setting("insert_deduplicate", 0).execute();
    again.await.unwrap();
    // As many, but copied from PostHog or brought in later.
    for n in 0..5 {
        let (copied, late) = (python("copied"), python("late"));
        s.store(copied, n, ago(1), (0, false)).await.unwrap();
        s.store(late, n, ago(1), (1, true)).await.unwrap();
    }
    let find = async || {
        let stop = CancellationToken::new();
        let done = crate::spikes::Spikes
            .run(&s.context, Value::Null, stop)
            .await;
        done.unwrap();
        let mut messages = s.messages();
        messages.retain(|(name, _)| name == "spiking");
        messages
    };
    let messages = find().await;
    assert_eq!(messages.len(), 1);
    let message = &messages[0].1;
    assert_eq!(message["distinct_id"], sudden["$exception_issue_id"]);
    assert_eq!(message["properties"]["current_bucket_value"], 5);
    assert_eq!(message["properties"]["computed_baseline"], 1.0);
    // Not again for a while.
    assert!(find().await.is_empty());
    let events = s.ask(Method::GET, "spike_events", Value::Null).await;
    let events = events["results"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["issue_id"], sudden["$exception_issue_id"]);
    assert_eq!(events[0]["current_bucket_value"], 5);
    assert_eq!(events[0]["computed_baseline"], 1.0);
    let stranger = s.other.id.0.to_string();
    let stranger = s
        .request(Method::GET, "spike_events", &stranger, Value::Null)
        .await;
    assert_eq!(stranger.status, 404);
}

fn filters(key: &str, value: &str) -> Value {
    json!({"type": "AND", "values": [
        {"type": "event", "key": key, "value": value, "operator": "exact"}]})
}

#[tokio::test]
async fn rules() {
    let s = setup().await;
    let now = Utc::now();
    let user = s.member().await;
    let assignee = json!({"type": "user", "id": user});
    let group = json!({"filters": filters("$exception_types", "Timeout"), "assignee": assignee});
    let group = s.ask(Method::POST, "rules/grouping_rules", group).await;
    let a = s.process(&error("Timeout", "a"), now).await.unwrap();
    let b = s
        .process(&error("Timeout", "completely different"), now)
        .await
        .unwrap();
    assert_eq!(a["$exception_issue_id"], b["$exception_issue_id"]);
    let expected = format!("custom-rule:{}", group["id"].as_str().unwrap());
    assert_eq!(a["$exception_fingerprint"], expected);
    let issue = format!("issues/{}", a["$exception_issue_id"].as_str().unwrap());
    let issue = s.ask(Method::GET, &issue, Value::Null).await;
    assert_eq!(issue["assignee"], assignee);

    let drop = json!({"filters": filters("$exception_values", "noise")});
    let drop = s.ask(Method::POST, "rules/suppression_rules", drop).await;
    assert!(s.process(&error("E", "noise"), now).await.is_none());
    let path = format!("rules/suppression_rules/{}", drop["id"].as_str().unwrap());
    let half = s
        .ask(Method::PATCH, &path, json!({"sampling_rate": 0.0}))
        .await;
    assert_eq!(half["filters"], drop["filters"]);
    assert!(s.process(&error("E", "noise"), now).await.is_some());
    s.ask(Method::DELETE, &path, Value::Null).await;

    let assign = json!({"filters": filters("$lib", "posthog-python"), "assignee": assignee});
    s.ask(Method::POST, "rules/assignment_rules", assign).await;
    let event = s.process(&error("Assigned", "x"), now).await.unwrap();
    let issue = format!("issues/{}", event["$exception_issue_id"].as_str().unwrap());
    assert_eq!(
        s.ask(Method::GET, &issue, Value::Null).await["assignee"],
        assignee
    );

    // The order.
    let second = json!({"filters": filters("$exception_types", "Timeout")});
    let second = s.ask(Method::POST, "rules/grouping_rules", second).await;
    let orders = json!({"orders": {second["id"].as_str().unwrap(): -1}});
    let list = s
        .ask(Method::PATCH, "rules/grouping_rules/reorder", orders)
        .await;
    assert_eq!(list["results"][0]["id"], second["id"]);

    for wrong in [
        json!({}),
        json!({"filters": {"type": "AND", "values": []}}),
        json!({"filters": {"type": "AND", "values": [
            {"type": "event", "key": "a", "operator": "regex", "value": "("}]}}),
        json!({"filters": filters("a", "b"), "sampling_rate": 2}),
        json!({"filters": filters("a", "b"), "assignee": {"type": "user", "id": 999_999_999}}),
    ] {
        s.refused("rules/suppression_rules", wrong).await;
    }
    let nobody = json!({"filters": filters("a", "b")});
    s.refused("rules/assignment_rules", nobody).await;
}

/// A short pattern can take a megabyte, and the rules are loaded with every batch.
#[tokio::test]
async fn rules_have_a_limit_for_memory() {
    let s = setup().await;
    let many = |pattern: &str, count: usize| {
        json!({"filters": {"type": "AND", "values": [{"type": "event", "key": "$exception_values",
            "operator": "regex", "value": vec![pattern; count]}]}})
    };
    let large = |count: usize| many(r"\w{20}", count);
    let path = "rules/suppression_rules";
    let caller = s.team.id.0.to_string();
    let detail = async |body: Value| {
        let answer = s.request(Method::POST, path, &caller, body).await;
        assert_eq!(answer.status, 400, "{}", answer.body);
        answer.body["detail"].as_str().unwrap().to_owned()
    };
    let error = detail(many("^noise$", 101)).await;
    assert!(error.contains("at most 100"), "{error}");
    for count in [60, 1000] {
        let error = detail(large(count)).await;
        assert!(error.contains("too much memory"), "{error}");
    }
    let first = s.ask(Method::POST, path, large(10)).await;
    // Too much only together with the first, unless it takes its place.
    s.refused(path, large(12)).await;
    let first = format!("{path}/{}", first["id"].as_str().unwrap());
    s.ask(Method::PATCH, &first, large(12)).await;
    s.ask(Method::DELETE, &first, Value::Null).await;
    // Postgres writes it with more spaces, but what was saved is also loaded.
    let mut long = json!({"filters": filters("$exception_values", "")});
    long["filters"]["values"][0]["value"] = json!(vec!["a"; 24_000]);
    let long = s.ask(Method::POST, path, long).await;
    let left_out = crate::rules_left_out(&s.context.postgres, s.team.id).await;
    assert_eq!(left_out.unwrap(), []);
    let long = format!("{path}/{}", long["id"].as_str().unwrap());
    s.ask(Method::DELETE, &long, Value::Null).await;

    // As an older version stored them. The last is small, but there is no memory left.
    let small = json!({"filters": filters("$exception_values", "noise")});
    for (place, filters) in [large(5), many("^noise$", 300), large(60), small]
        .iter()
        .enumerate()
    {
        sqlx::query(
            "INSERT INTO error_rules (team_id, kind, filters, order_key) \
             VALUES ($1, 'suppression', $2, $3)",
        )
        .bind(s.team.id)
        .bind(&filters["filters"])
        .bind(place as i32)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    }
    let left_out = crate::rules_left_out(&s.context.postgres, s.team.id);
    let left_out: Vec<LeftOut> = left_out.await.unwrap().iter().map(|one| one.1).collect();
    let expected = [LeftOut::Unreadable, LeftOut::NoMemory, LeftOut::NoMemory];
    assert_eq!(left_out, expected);
    let now = Utc::now();
    // The first still works, and the others stop nothing.
    let long = "a".repeat(30);
    assert!(s.process(&error_of(&long), now).await.is_none());
    assert!(s.process(&error_of("noise"), now).await.is_some());
}

fn error_of(value: &str) -> Value {
    json!({"$exception_list": [{"type": "E", "value": value}]})
}

/// Anybody can name maps that are stored, and as many as they like.
#[tokio::test]
async fn stored_maps_are_read_once_and_not_all_together() {
    let s = setup().await;
    let chunk = Uuid::new_v4().to_string();
    s.upload(&chunk, pack(SCRIPT, MAP).unwrap(), "one").await;
    s.process(&browser("https://a.invalid/x.js", Some(&chunk)), Utc::now())
        .await
        .unwrap();
    let keys = s.context.blobs.list("symbolsets/", "", 10).await.unwrap();
    assert_eq!(keys.len(), 2, "{keys:?}");
    // The file itself is not needed any more.
    s.context.blobs.put(&keys[0], "x".into()).await.unwrap();
    let fresh = Processor::new(s.context.clone());
    let item = |frames: Vec<Value>| Item {
        uuid: Uuid::now_v7(),
        timestamp: Utc::now(),
        is_historical: false,
        patience: Patience::Here,
        properties: json!({"$exception_list": [{"type": "E", "value": "v",
            "stacktrace": {"type": "raw", "frames": frames}}]})
        .to_string(),
    };
    let named = |chunk: &str| {
        json!({"platform": "web:javascript", "chunk_id": chunk, "lineno": 1, "colno": 11,
            "function": "t", "in_app": true})
    };
    let read = async |processor: &Processor, frames: Vec<Value>| {
        let done = processor.process(s.team.id, &[item(frames)]).await.unwrap();
        match done.into_iter().next().unwrap() {
            Outcome::Stored(properties) => serde_json::from_str::<Value>(&properties).unwrap(),
            _ => panic!("dropped"),
        }
    };
    let event = read(&fresh, vec![named(&chunk)]).await;
    assert_eq!(frame(&event)["source"], "src/app.js", "{event}");

    // Four with 45 MB of code each: the last ones have to wait.
    let mut frames = vec![];
    for n in 0..4 {
        let mut map: Value = serde_json::from_str(MAP).unwrap();
        map["sourcesContent"][1] = format!("{n}{}", "x".repeat(45 << 20)).into();
        let chunk = Uuid::new_v4().to_string();
        let packed = pack(SCRIPT, &map.to_string()).unwrap();
        s.upload(&chunk, packed, &format!("large {n}")).await;
        frames.push(named(&chunk));
    }
    let event = read(&fresh, frames).await;
    let frames = &event["$exception_list"][0]["stacktrace"]["frames"];
    let frames = frames.as_array().unwrap();
    let resolved = frames.iter().filter(|frame| frame["resolved"] == true);
    assert_eq!(resolved.count(), 3, "{:?}", frames[3]["resolve_failure"]);
}

#[tokio::test]
async fn rules_for_severity_and_tags() {
    let s = setup().await;
    let issue_of = async |event: Value| {
        let event = s.capture(event, 1, Utc::now()).await.unwrap();
        let id = event["$exception_issue_id"].as_str().unwrap().to_owned();
        s.ask(Method::GET, &format!("issues/{id}"), Value::Null)
            .await
    };
    let early = issue_of(error("Payment", "early")).await;
    assert_eq!(early["tags"], json!([]));

    let filter = filters("$exception_types", "Payment");
    let severe = json!({"filters": filter, "severity": "critical"});
    let rule = s.ask(Method::POST, "rules/severity_rules", severe).await;
    assert_eq!(rule["severity"], "critical");
    let tag = json!({"filters": filter, "tag": " billing "});
    let rule = s.ask(Method::POST, "rules/tag_rules", tag).await;
    assert_eq!(rule["tag"], "billing");
    let mut leveled = error("Payment", "new");
    leveled["$exception_fingerprint"] = "new".into();
    leveled["$exception_level"] = "info".into();
    let new = issue_of(leveled.clone()).await;
    assert_eq!(new["severity"], "critical");
    assert_eq!(new["tags"], json!(["billing"]));
    // The app knows better.
    leveled["$exception_fingerprint"] = "own".into();
    leveled["$issue_severity"] = "low".into();
    assert_eq!(issue_of(leveled).await["severity"], "low");
    // An old issue gets the tag with its next exception, but no severity.
    let next = issue_of(error("Payment", "early")).await;
    assert_eq!(next["id"], early["id"]);
    assert_eq!(next["severity"], Value::Null);
    assert_eq!(next["tags"], json!(["billing"]));
    let other = issue_of(error("Other", "x")).await;
    assert_eq!(other["tags"], json!([]));

    let bulk = async |action: &str, ids: Value, tag: &str| {
        let body = json!({"action": action, "ids": ids, "tag": tag});
        s.ask(Method::POST, "issues/bulk", body).await;
    };
    // What a person took away stays away, also with a server that has just started.
    bulk("remove_tag", json!([early["id"]]), "billing").await;
    let body = error("Payment", "early");
    let item = Item {
        uuid: Uuid::now_v7(),
        timestamp: Utc::now(),
        is_historical: false,
        patience: Patience::Here,
        properties: body.to_string(),
    };
    let fresh = Processor::new(s.context.clone());
    fresh.process(s.team.id, &[item]).await.unwrap();
    assert_eq!(issue_of(error("Payment", "early")).await["tags"], json!([]));
    bulk("add_tag", json!([early["id"], other["id"]]), "later").await;
    let names = s.ask(Method::GET, "tags", Value::Null).await;
    assert_eq!(names["results"], json!(["billing", "later"]));
    assert_eq!(s.issues(json!({"tag": "later"})).await.len(), 2);
    assert_eq!(s.issues(json!({"tag": "billing"})).await.len(), 2);
    assert_eq!(s.issues(json!({"tag": "none"})).await.len(), 0);

    // Merged issues bring theirs, but not what was taken away.
    let merge = format!("issues/{}/merge", early["id"].as_str().unwrap());
    bulk("add_tag", json!([new["id"]]), "third").await;
    let merged = json!({"ids": [new["id"], other["id"]]});
    let merged = s.ask(Method::POST, &merge, merged).await;
    assert_eq!(merged["tags"], json!(["later", "third"]));
    let split = format!("issues/{}/split", early["id"].as_str().unwrap());
    let part = json!({"fingerprints": [merged["fingerprints"][0]["fingerprint"]]});
    let split = s.ask(Method::POST, &split, part).await;
    let split = split["new_issue_ids"][0].as_str().unwrap().to_owned();
    let split = s
        .ask(Method::GET, &format!("issues/{split}"), Value::Null)
        .await;
    assert_eq!(split["tags"], json!(["later", "third"]));

    let any = filters("a", "b");
    for (kind, wrong) in [
        ("severity_rules", json!({ "filters": any })),
        ("severity_rules", json!({"filters": any, "severity": "bad"})),
        (
            "severity_rules",
            json!({"filters": any, "severity": "low", "tag": "x"}),
        ),
        ("tag_rules", json!({ "filters": any })),
        ("tag_rules", json!({"filters": any, "tag": " "})),
        ("tag_rules", json!({"filters": any, "tag": "\0"})),
        ("tag_rules", json!({"filters": any, "tag": "x".repeat(129)})),
        ("grouping_rules", json!({"filters": any, "tag": "x"})),
    ] {
        s.refused(&format!("rules/{kind}"), wrong).await;
    }
    s.refused(
        "issues/bulk",
        json!({"action": "add_tag", "ids": [early["id"]]}),
    )
    .await;

    // Not for another project.
    let own = s.other.id.0.to_string();
    let answer = s.request(Method::GET, "tags", &own, Value::Null).await;
    assert_eq!(answer.status, 404);
    let foreign = Request::post(format!("/api/projects/{own}/error_tracking/issues/bulk"))
        .header(header::AUTHORIZATION, format!("Test {own}"))
        .header(header::CONTENT_TYPE, "application/json");
    let body = json!({"action": "add_tag", "ids": [early["id"]], "tag": "foreign"});
    let answer = s
        .send(foreign.body(Body::from(body.to_string())).unwrap())
        .await;
    assert_eq!(answer.status, 200);
    let names = s.ask(Method::GET, "tags", Value::Null).await;
    assert_eq!(names["results"], json!(["billing", "later", "third"]));
}

#[tokio::test]
async fn lists_with_counts() {
    let s = setup().await;
    let now = Utc::now();
    let hours = |hours| now - TimeDelta::hours(hours);
    let mut with_session = python("buy");
    with_session["$session_id"] = "session-1".into();
    with_session["$browser"] = "Firefox".into();
    with_session["$exception_fingerprint"] = "buy".into();
    let buy = s.capture(with_session.clone(), 1, hours(30)).await.unwrap();
    s.capture(with_session, 1, hours(5)).await.unwrap();
    // The file where it happened comes last, which is what PostHog shows.
    let mut deep = python("buy");
    deep["$exception_fingerprint"] = "buy".into();
    let frames = &mut deep["$exception_list"][0]["stacktrace"]["frames"];
    let mut last = frames[0].clone();
    last["filename"] = "app/bank.py".into();
    frames.as_array_mut().unwrap().push(last);
    let deep = s.capture(deep, 2, hours(1)).await.unwrap();
    assert_eq!(deep["$exception_issue_id"], buy["$exception_issue_id"]);
    s.capture(python("sell"), 1, hours(2)).await.unwrap();
    s.capture(python("old"), 1, hours(24 * 20)).await.unwrap();
    s.capture(json!({"$exception_list": []}), 1, hours(1))
        .await
        .unwrap();

    let list = s.issues(json!({})).await;
    assert_eq!(list.len(), 2);
    let first = &list[0];
    assert_eq!(first["id"], buy["$exception_issue_id"]);
    let numbers = &first["aggregations"];
    assert_eq!(numbers["occurrences"], 3);
    assert_eq!(numbers["users"], 2);
    assert_eq!(numbers["sessions"], 1);
    let buckets = numbers["volume_buckets"].as_array().unwrap();
    let total: u64 = buckets.iter().map(|b| b["value"].as_u64().unwrap()).sum();
    assert_eq!((buckets.len(), total), (30, 3), "{buckets:?}");
    assert_eq!(first["source"], "app/bank.py");
    assert_eq!(first["library"], "posthog-python");

    let count = async |query: Value| s.issues(query).await.len();
    assert_eq!(count(json!({"date_range": {"date_from": "-30d"}})).await, 3);
    assert_eq!(
        count(json!({"date_range": {"date_from": "-4h"}, "limit": 1})).await,
        1
    );
    assert_eq!(count(json!({"search": "VALUE"})).await, 2);
    assert_eq!(count(json!({"search": "100%"})).await, 0);
    assert_eq!(count(json!({"status": "resolved"})).await, 0);
    assert_eq!(count(json!({"assignee": 5})).await, 0);
    let firefox = json!([{"type": "event", "key": "$browser", "value": ["Firefox"],
        "operator": "exact"}]);
    assert_eq!(count(json!({ "filters": firefox })).await, 1);
    let order = json!({"order_by": "users", "ascending": true});
    assert_eq!(s.issues(order).await[1]["id"], first["id"]);

    let id = first["id"].as_str().unwrap();
    let numbers = format!("issues/{id}/numbers");
    let numbers = s.ask(Method::POST, &numbers, json!({"buckets": 10})).await;
    assert_eq!(numbers["occurrences"], 3);
    assert_eq!(numbers["users"], 2);
    let shares = &numbers["breakdowns"]["$browser"];
    assert_eq!(shares, &json!([{"value": "Firefox", "count": 2}]));
    assert_eq!(numbers["volume_buckets"].as_array().unwrap().len(), 10);

    let events = format!("issues/{id}/events");
    let events = s.ask(Method::POST, &events, json!({"limit": 2})).await;
    assert_eq!(events["has_more"], true);
    let events = events["results"].as_array().unwrap();
    assert_eq!(events[0]["distinct_id"], "d2");
    assert_eq!(events[1]["session_id"], "session-1");
    assert_eq!(events[1]["has_recording"], false);
    assert_eq!(frame(&events[1]["properties"])["resolved_name"], "buy");
}

#[tokio::test]
async fn parts_of_an_issue() {
    let s = setup().await;
    let now = Utc::now();
    let mut ids = vec![];
    for (n, browser) in ["Firefox", "Firefox", "it's `odd` \\", ""]
        .into_iter()
        .enumerate()
    {
        let mut event = python("buy");
        event["$exception_fingerprint"] = "buy".into();
        event["$session_id"] = format!("part-{n}").into();
        if !browser.is_empty() {
            event["$browser"] = browser.into();
            event["odd ` name \\"] = "x".into();
        }
        let at = now - TimeDelta::hours(n as i64 + 1);
        ids.push(s.capture(event, n as u128 + 1, at).await.unwrap());
    }
    let sell = s.capture(python("sell"), 1, now).await.unwrap();
    let id = ids[0]["$exception_issue_id"].as_str().unwrap();
    let ask = async |part: &str, body: Value| {
        s.ask(Method::POST, &format!("issues/{id}/{part}"), body)
            .await
    };

    // Every property, with those that do not have it.
    let shares = ask("breakdown", json!({"property": "$browser"})).await;
    let expected = json!({"total": 4, "results": [{"value": "Firefox", "count": 2},
        {"value": "it's `odd` \\", "count": 1}, {"value": null, "count": 1}]});
    assert_eq!(shares["total"], expected["total"]);
    for one in expected["results"].as_array().unwrap() {
        assert!(shares["results"].as_array().unwrap().contains(one), "{one}");
    }
    let odd = ask(
        "breakdown",
        json!({"property": "odd ` name \\", "limit": 1}),
    )
    .await;
    assert_eq!(
        odd,
        json!({"total": 4, "results": [{"value": "x", "count": 3}]})
    );
    for wrong in ["", "a{b}"] {
        let body = json!({ "property": wrong });
        s.refused(&format!("issues/{id}/breakdown"), body).await;
    }

    // One of them, and those with some text.
    let all = ask("events", json!({})).await["results"].clone();
    assert_eq!(all.as_array().unwrap().len(), 4);
    let one = ask("events", json!({ "uuid": all[2]["uuid"] })).await;
    assert_eq!(one["results"].as_array().unwrap().len(), 1);
    assert_eq!(one["results"][0]["uuid"], all[2]["uuid"]);
    let count = async |search: &str| {
        let events = ask("events", json!({ "search": search })).await;
        let numbers = ask("numbers", json!({ "search": search })).await;
        let events = events["results"].as_array().unwrap().len();
        assert_eq!(numbers["occurrences"], events, "{search}");
        events
    };
    assert_eq!(count("BUY").await, 4);
    assert_eq!(count("d3").await, 1);
    assert_eq!(count("100%").await, 0);
    // None of these sessions has a recording.
    let recorded = ask("events", json!({"with_recording": true})).await;
    assert_eq!(recorded["results"], json!([]));

    // One of two filters is enough.
    let filter = |key: &str, value: &str| json!({"type": "event", "key": key, "value": [value], "operator": "exact"});
    let pair = [
        filter("$browser", "Firefox"),
        filter("$session_id", "part-3"),
    ];
    let any = json!({"type": "OR", "values": pair});
    let any = ask("numbers", json!({ "filters": any })).await;
    assert_eq!(any["occurrences"], 3);
    let both = ask("numbers", json!({ "filters": pair })).await;
    assert_eq!(both["occurrences"], 0);

    let list = s.issues(json!({ "exclude": [id] })).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], sell["$exception_issue_id"]);
    assert_eq!(list[0]["function"], "sell");
    let many = vec![Uuid::nil(); 1001];
    s.refused("issues/query", json!({ "exclude": many })).await;
}

#[tokio::test]
async fn links_to_tickets() {
    let s = setup().await;
    let mut ids = vec![];
    for name in ["a", "b"] {
        let event = s.capture(python(name), 1, Utc::now()).await.unwrap();
        ids.push(event["$exception_issue_id"].as_str().unwrap().to_owned());
    }
    let path = |n: usize| format!("issues/{}/links", ids[n]);
    let ticket = json!({"url": " https://tickets.example/A-1 "});
    s.ask(Method::POST, &path(0), ticket.clone()).await;
    let twice = s.ask(Method::POST, &path(0), ticket.clone()).await;
    assert_eq!(twice["links"].as_array().unwrap().len(), 1);
    assert_eq!(twice["links"][0]["url"], "https://tickets.example/A-1");
    for wrong in [
        "",
        "tickets",
        "javascript:alert(1)",
        "https://a:b@c.example/",
    ] {
        s.refused(&path(0), json!({ "url": wrong })).await;
    }
    // They come along when issues are merged.
    s.ask(Method::POST, &path(1), ticket).await;
    let other = json!({"url": "https://tickets.example/A-2"});
    s.ask(Method::POST, &path(1), other).await;
    let merge = format!("issues/{}/merge", ids[0]);
    let merged = s
        .ask(Method::POST, &merge, json!({ "ids": [ids[1]] }))
        .await;
    let links = merged["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let link = format!("{}/{}", path(0), links[0]["id"].as_str().unwrap());
    let stranger = s.other.id.0.to_string();
    // Through a project of their own.
    let foreign = Request::builder()
        .method(Method::DELETE)
        .uri(format!("/api/projects/{stranger}/error_tracking/{link}"))
        .header(header::AUTHORIZATION, format!("Test {stranger}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(s.send(foreign).await.status, 404);
    let left = s.ask(Method::DELETE, &link, Value::Null).await;
    assert_eq!(left["links"].as_array().unwrap().len(), 1);
    let caller = s.team.id.0.to_string();
    let again = s.request(Method::DELETE, &link, &caller, Value::Null).await;
    assert_eq!(again.status, 404);
    let reader = format!("{caller} readonly");
    let body = json!({"url": "https://tickets.example/A-3"});
    let answer = s.request(Method::POST, &path(0), &reader, body).await;
    assert_eq!(answer.status, 403);
}

#[tokio::test]
async fn trying_and_deleting_rules() {
    let s = setup().await;
    for (n, name) in ["a", "a", "b"].into_iter().enumerate() {
        let at = Utc::now() - TimeDelta::days(n as i64 * 5);
        s.capture(error(name, "x"), 1, at).await.unwrap();
    }
    let test = async |filters: Value, from: &str| {
        let body = json!({"filters": filters, "date_range": {"date_from": from}});
        s.ask(Method::POST, "rules/suppression_rules/test", body)
            .await
    };
    let type_a = filters("$exception_types", "a");
    let found = test(type_a.clone(), "-1d").await;
    assert_eq!(found, json!({"exceptions": 1, "issues": 1}));
    let found = test(type_a.clone(), "-30d").await;
    assert_eq!(found, json!({"exceptions": 2, "issues": 1}));
    let any = json!({"type": "OR", "values": [type_a.clone(), filters("$exception_types", "b")]});
    let found = test(any, "-30d").await;
    assert_eq!(found, json!({"exceptions": 3, "issues": 2}));
    let none = json!({"type": "AND", "values": []});
    s.refused("rules/tag_rules/test", json!({ "filters": none }))
        .await;

    let mut rules = vec![];
    for _ in 0..3 {
        let rule = json!({ "filters": type_a });
        let rule = s.ask(Method::POST, "rules/suppression_rules", rule).await;
        assert_eq!(rule["created_at"], rule["updated_at"]);
        rules.push(rule["id"].clone());
    }
    let delete = json!({"ids": [rules[0], rules[2], Uuid::new_v4()]});
    // They are of another kind.
    s.ask(
        Method::POST,
        "rules/grouping_rules/bulk_delete",
        delete.clone(),
    )
    .await;
    let left = async || {
        let left = s.ask(Method::GET, "rules/suppression_rules", Value::Null);
        left.await["results"].as_array().unwrap().clone()
    };
    assert_eq!(left().await.len(), 3);
    s.ask(Method::POST, "rules/suppression_rules/bulk_delete", delete)
        .await;
    let left = left().await;
    assert_eq!((left.len(), &left[0]["id"]), (1, &rules[1]));
    s.refused("rules/suppression_rules/bulk_delete", json!({"ids": []}))
        .await;
}

#[tokio::test]
async fn sorting_and_deleting_source_maps() {
    let s = setup().await;
    let git = json!({"git": {"commit_id": "ABCDEF123"}});
    let release = json!({"version": "1.0", "project": "shop", "metadata": git});
    let release = s.ask(Method::POST, "releases", release).await;
    for chunk in ["one", "two", "three"] {
        s.upload(chunk, b"x".to_vec(), chunk).await;
    }
    sqlx::query(
        "UPDATE error_symbol_sets SET release_id = $2::uuid, last_used = now() + interval '1 day' \
         WHERE team_id = $1 AND ref = 'one'",
    )
    .bind(s.team.id)
    .bind(release["id"].as_str().unwrap())
    .execute(&s.context.postgres)
    .await
    .unwrap();
    let list = async |query: &str| {
        let path = format!("symbol_sets?{query}");
        let list = s.ask(Method::GET, &path, Value::Null).await;
        let list = list["results"].as_array().unwrap().clone();
        let names = list
            .iter()
            .map(|set| set["ref"].as_str().unwrap().to_owned());
        (names.collect::<Vec<_>>(), list)
    };
    assert_eq!(list("").await.0, ["three", "two", "one"]);
    assert_eq!(list("order_by=created_at").await.0, ["one", "two", "three"]);
    assert_eq!(list("order_by=-last_used").await.0[0], "one");
    assert_eq!(list("search=abcdef1").await.0, ["one"]);
    let caller = s.team.id.0.to_string();
    let wrong = "symbol_sets?order_by=size";
    let wrong = s.request(Method::GET, wrong, &caller, Value::Null).await;
    assert_eq!(wrong.status, 400);

    let all = list("").await.1;
    let ids = json!({"ids": [all[0]["id"], all[1]["id"]]});
    let reader = format!("{caller} readonly");
    let path = "symbol_sets/bulk_delete";
    let answer = s.request(Method::POST, path, &reader, ids.clone()).await;
    assert_eq!(answer.status, 403);
    s.ask(Method::POST, path, ids).await;
    assert_eq!(list("").await.0, ["one"]);
}

#[tokio::test]
async fn merging_and_splitting() {
    let s = setup().await;
    let now = Utc::now() - TimeDelta::minutes(10);
    let mut ids = vec![];
    for name in ["a", "b", "c"] {
        let event = s.capture(python(name), 1, now).await.unwrap();
        ids.push(event["$exception_issue_id"].as_str().unwrap().to_owned());
    }
    let merge = format!("issues/{}/merge", ids[0]);
    let merged = s
        .ask(Method::POST, &merge, json!({"ids": [ids[1], ids[2]]}))
        .await;
    assert_eq!(merged["fingerprints"].as_array().unwrap().len(), 3);
    let list = s.issues(json!({})).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["aggregations"]["occurrences"], 3);
    // One person, though the events were stored with three issues.
    assert_eq!(list[0]["aggregations"]["users"], 1);
    // New events and old links find it.
    let next = s.capture(python("b"), 1, now).await.unwrap();
    assert_eq!(next["$exception_issue_id"], json!(ids[0]));
    let old = s
        .ask(Method::GET, &format!("issues/{}", ids[1]), Value::Null)
        .await;
    assert_eq!(old["id"], json!(ids[0]));

    let split = format!("issues/{}/split", ids[0]);
    let all: Vec<_> = merged["fingerprints"].as_array().unwrap().iter().collect();
    let all: Vec<_> = all.iter().map(|f| f["fingerprint"].clone()).collect();
    s.refused(&split, json!({ "fingerprints": all })).await;
    s.refused(&split, json!({"fingerprints": ["unknown"]}))
        .await;
    let fingerprint = &next["$exception_fingerprint"];
    let new = s
        .ask(Method::POST, &split, json!({"fingerprints": [fingerprint]}))
        .await;
    let new = &new["new_issue_ids"][0];
    let mut counts: Vec<_> = s.issues(json!({})).await;
    counts.sort_by_key(|issue| issue["id"] == *new);
    let counts: Vec<_> = counts
        .iter()
        .map(|i| &i["aggregations"]["occurrences"])
        .collect();
    assert_eq!(counts, [2, 2]);

    let gone = json!({"ids": [Uuid::new_v4()]});
    let caller = s.team.id.0.to_string();
    let answer = s.request(Method::POST, &merge, &caller, gone).await;
    assert_eq!(answer.status, 404);
}

#[tokio::test]
async fn assigning_and_changing_many() {
    let mut s = setup().await;
    s.team.organization_id = testing::own_organization(&s.context, &s.team).await;
    let teams = FakeTeams(vec![Arc::new(s.team.clone())]);
    s.context.auth = Arc::new(FakeAuth(teams));
    let user = s.member().await;
    let mut ids = vec![];
    for name in ["a", "b"] {
        let event = s.capture(python(name), 1, Utc::now()).await.unwrap();
        ids.push(event["$exception_issue_id"].as_str().unwrap().to_owned());
    }
    let assign = format!("issues/{}/assign", ids[0]);
    let assignee = json!({"type": "user", "id": user});
    let issue = s
        .ask(Method::PATCH, &assign, json!({ "assignee": assignee }))
        .await;
    assert_eq!(issue["assignee"], assignee);
    let issue = s
        .ask(Method::PATCH, &assign, json!({"assignee": null}))
        .await;
    assert_eq!(issue["assignee"], Value::Null);

    // In a private project only who was added, and admins.
    let rule = json!({"filters": filters("$lib", "posthog-python"), "assignee": assignee});
    s.ask(Method::POST, "rules/assignment_rules", rule).await;
    let run = async |sql: &'static str, user: UserId| {
        let query = sqlx::query(sql).bind(s.team.project_id).bind(user);
        query.execute(&s.context.postgres).await.unwrap();
    };
    run(
        "UPDATE projects SET is_private = true WHERE id = $1 AND $2 > 0",
        user,
    )
    .await;
    let caller = s.team.id.0.to_string();
    let change = json!({ "assignee": assignee });
    let answer = s.request(Method::PATCH, &assign, &caller, change).await;
    assert_eq!(answer.status, 400, "{}", answer.body);
    let new = s.process(&python("later"), Utc::now()).await.unwrap();
    let new = format!("issues/{}", new["$exception_issue_id"].as_str().unwrap());
    let new = s.ask(Method::GET, &new, Value::Null).await;
    assert_eq!(new["assignee"], Value::Null, "the rule names nobody now");
    let admin = s.member().await;
    run(
        "UPDATE organization_members SET level = 8 WHERE $1 > 0 AND user_id = $2",
        admin,
    )
    .await;
    run(
        "INSERT INTO project_members (project_id, organization_id, user_id)
         SELECT $1, organization_id, user_id FROM organization_members WHERE user_id = $2",
        user,
    )
    .await;
    for user in [user, admin] {
        let assignee = json!({"type": "user", "id": user});
        let change = json!({ "assignee": assignee });
        assert_eq!(
            s.ask(Method::PATCH, &assign, change).await["assignee"],
            assignee
        );
    }
    // Those whom the settings of the organisation keep out.
    for rule in ["allowed_domains = '{nobody.example}'", "enforce_2fa = true"] {
        let from = "FROM projects p WHERE p.id = $1 AND $2 > 0 AND o.id = p.organization_id";
        let set = format!("UPDATE organizations o SET {rule} {from}");
        let query = sqlx::query(sqlx::AssertSqlSafe(set)).bind(s.team.project_id);
        query.bind(user).execute(&s.context.postgres).await.unwrap();
        let change = json!({ "assignee": assignee });
        let answer = s.request(Method::PATCH, &assign, &caller, change).await;
        assert_eq!(answer.status, 400, "{rule}: {}", answer.body);
        let back = "UPDATE organizations o SET allowed_domains = NULL, enforce_2fa = false \
            FROM projects p WHERE p.id = $1 AND $2 > 0 AND o.id = p.organization_id";
        run(back, user).await;
    }

    let many = json!({"action": "set_status", "ids": ids, "status": "resolved"});
    s.ask(Method::POST, "issues/bulk", many).await;
    for id in &ids {
        let issue = s
            .ask(Method::GET, &format!("issues/{id}"), Value::Null)
            .await;
        assert_eq!(issue["status"], "resolved");
    }
    s.refused("issues/bulk", json!({"action": "set_status", "ids": ids}))
        .await;
    let severe = json!({"action": "set_severity", "ids": [ids[0]], "severity": "critical"});
    s.ask(Method::POST, "issues/bulk", severe).await;
    let found = s.issues(json!({"severity": "critical"})).await;
    assert_eq!((found.len(), &found[0]["id"]), (1, &json!(ids[0])));
    assert_eq!(found[0]["severity"], "critical");
    let mild = json!({"action": "set_severity", "ids": [ids[1]], "severity": "medium"});
    s.ask(Method::POST, "issues/bulk", mild).await;
    // By how bad they are, and not by the name of it.
    for (ascending, expected) in [(false, [&ids[0], &ids[1]]), (true, [&ids[1], &ids[0]])] {
        let order = json!({"order_by": "severity", "ascending": ascending});
        let found = s.issues(order).await;
        let found: Vec<_> = found.iter().map(|issue| &issue["id"]).collect();
        assert_eq!(found, expected, "{ascending}");
    }
    let last = json!({"action": "set_severity", "ids": [ids[0]], "severity": null});
    s.ask(Method::POST, "issues/bulk", last).await;
    let found = s.issues(json!({"order_by": "severity"})).await;
    assert_eq!(found[0]["id"], json!(ids[1]), "those without one are last");
    let none = json!({"action": "set_severity", "ids": ids, "severity": null});
    s.ask(Method::POST, "issues/bulk", none).await;
    assert!(s.issues(json!({"severity": "critical"})).await.is_empty());
    let wrong = json!({"action": "set_severity", "ids": ids, "severity": "bad"});
    s.refused("issues/bulk", wrong).await;
    s.refused("issues/bulk", json!({"action": "explode", "ids": ids}))
        .await;
    let role = json!({"action": "assign", "ids": ids, "assignee": {"type": "role", "id": 1}});
    s.refused("issues/bulk", role).await;
}

#[tokio::test]
async fn others_see_and_change_nothing() {
    let s = setup().await;
    let event = s.process(&python("buy"), Utc::now()).await.unwrap();
    let id = event["$exception_issue_id"].as_str().unwrap();
    let path = format!("issues/{id}");
    let change = json!({"status": "resolved"});
    let other = s.other.id.0.to_string();
    let answer = s.request(Method::GET, &path, &other, Value::Null).await;
    assert_eq!(answer.status, 404);
    let own = s.team.id.0;
    let answer = s
        .request(
            Method::PATCH,
            &path,
            &format!("{own} readonly"),
            change.clone(),
        )
        .await;
    assert_eq!(answer.status, 403);
    let answer = s.request(Method::POST, "issues/query", "", json!({})).await;
    assert_eq!(answer.status, 404);

    // Somebody of the other project, with its own address.
    let url = |path: &str| format!("/api/projects/{other}/error_tracking/{path}");
    let ask = async |method: Method, path: &str, body: Value| {
        let request = Request::builder().method(method).uri(url(path));
        let request = request
            .header(header::AUTHORIZATION, format!("Test {other}"))
            .header(header::CONTENT_TYPE, "application/json");
        s.send(request.body(Body::from(body.to_string())).unwrap())
            .await
    };
    assert_eq!(ask(Method::GET, &path, Value::Null).await.status, 404);
    assert_eq!(ask(Method::PATCH, &path, change).await.status, 404);
    let bulk = json!({"action": "set_status", "ids": [id], "status": "resolved"});
    assert_eq!(ask(Method::POST, "issues/bulk", bulk).await.status, 200);
    let issue = s.ask(Method::GET, &path, Value::Null).await;
    assert_eq!(issue["status"], "active");
    let frames = json!({"raw_ids": [frame(&event)["raw_id"]]});
    let frames = ask(Method::POST, "stack_frames/batch_get", frames).await;
    assert_eq!(frames.body["results"], json!([]));

    let forged = Request::put("/api/error_tracking/symbol_set_file?pass=abc");
    let forged = s.send(forged.body(Body::from("x")).unwrap()).await;
    assert_eq!(forged.status, 403);
}

#[tokio::test]
async fn files_that_nobody_needs_are_deleted() {
    let s = setup().await;
    let chunk = Uuid::new_v4().to_string();
    s.upload(&chunk, pack(SCRIPT, MAP).unwrap(), "one").await;
    let old = "symbolsets/0190a0a0-0000-7000-8000-000000000001";
    let new = crate::symbols::new_key();
    // Used, though its name is old.
    let used = "symbolsets/0190a0a0-0000-7000-8000-000000000002";
    let sql = "UPDATE error_symbol_sets SET file_key = $1 WHERE team_id = $2";
    let sql = sqlx::query(sql).bind(used).bind(s.team.id);
    sql.execute(&s.context.postgres).await.unwrap();
    let uploaded = s.context.blobs.list("symbolsets/", "", 10).await.unwrap();
    s.context.blobs.delete(&uploaded[0]).await.unwrap();
    for key in [old, new.as_str(), used] {
        for key in [key.to_owned(), format!("{key}.quick")] {
            s.context.blobs.put(&key, "x".into()).await.unwrap();
        }
    }
    for (name, is_copied) in [("own/0", false), ("copied/0", true)] {
        sqlx::query(
            "INSERT INTO error_frames (team_id, raw_id, contents, seen_at, is_copied) \
             VALUES ($1, $2, '{}', now() - interval '1 year', $3)",
        )
        .bind(s.team.id)
        .bind(name)
        .bind(is_copied)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    }
    let clean = crate::jobs::Clean;
    let done = clean
        .run(&s.context, json!({}), CancellationToken::new())
        .await;
    done.unwrap();
    let left = s.context.blobs.list("symbolsets/", "", 10).await.unwrap();
    let quick = [format!("{used}.quick"), format!("{new}.quick")];
    let [used_quick, new_quick] = quick;
    assert_eq!(left, [used.to_owned(), used_quick, new, new_quick]);
    let frames: Vec<String> =
        sqlx::query_scalar("SELECT raw_id FROM error_frames WHERE team_id = $1")
            .bind(s.team.id)
            .fetch_all(&s.context.postgres)
            .await
            .unwrap();
    assert_eq!(frames, ["copied/0"]);
}

#[tokio::test]
async fn nothing_changes_if_postgres_is_away() {
    let s = setup().await;
    let mut context = s.context.clone();
    context.postgres = sqlx::postgres::PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(200))
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    let items = [Item {
        uuid: Uuid::now_v7(),
        timestamp: Utc::now(),
        is_historical: false,
        patience: Patience::Here,
        properties: python("buy").to_string(),
    }];
    let result = Processor::new(context).process(s.team.id, &items).await;
    assert!(result.is_err());
}
