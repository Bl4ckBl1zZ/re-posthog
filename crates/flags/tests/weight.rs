//! Small text can take a hundred times its size once it is read. What is stored about a person
//! must not fill the memory, however many ask at the same time.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing;
use app_flags::request::FlagsRequest;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;

/// As in the server.
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// The place for heavy requests and the memory are those of the process.
static ALONE: Mutex<()> = Mutex::const_new(());

const PERSON_BYTES: usize = 655_360;
/// `AT_ONCE` can ask for more. Without optimisation they need longer than an SDK waits.
fn at_once() -> usize {
    let number = std::env::var("AT_ONCE").ok();
    number.map_or(24, |number| number.parse().unwrap())
}

/// Many tiny values, as large as the properties of a person may be.
fn tiny_values() -> Value {
    vec![json!({"": 0}); (PERSON_BYTES - 100) / 8].into()
}

/// Memory of this process now, in MB.
fn used() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with("VmRSS"));
    let number = line.unwrap().split_whitespace().nth(1).unwrap();
    number.parse::<u64>().unwrap() / 1000
}

/// The result, and by how many MB the memory grew meanwhile.
async fn growth<T>(work: impl Future<Output = T>) -> (T, u64) {
    static DONE: AtomicBool = AtomicBool::new(false);
    DONE.store(false, Ordering::SeqCst);
    let start = used();
    let watch = std::thread::spawn(move || {
        let mut most = start;
        while !DONE.load(Ordering::SeqCst) {
            most = most.max(used());
            std::thread::sleep(Duration::from_micros(200));
        }
        most
    });
    let result = work.await;
    DONE.store(true, Ordering::SeqCst);
    (result, watch.join().unwrap() - start)
}

#[derive(Clone)]
struct Server {
    context: Context,
    router: Router,
    team: Team,
    _alone: Arc<MutexGuard<'static, ()>>,
}

fn filter(kind: &str, key: &str, operator: &str, value: &str) -> Value {
    let mut filter = json!({"key": key, "type": kind, "operator": operator, "value": value});
    if kind == "group" {
        filter["group_type_index"] = 0.into();
    }
    filter
}

fn condition(filter: Value) -> Value {
    json!({"groups": [{"properties": [filter], "rollout_percentage": 100}]})
}

impl Server {
    async fn start(flags: &[(&str, Value)]) -> Self {
        let alone = ALONE.lock().await;
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        for (key, filters) in flags {
            sqlx::query("INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3)")
                .bind(team.id)
                .bind(key)
                .bind(filters)
                .execute(&context.postgres)
                .await
                .unwrap();
        }
        let context = testing::context_with(vec![team.clone()]);
        let router = app_flags::routes().split_for_parts().0;
        Self {
            router: router.with_state(context.clone()),
            context,
            team,
            _alone: Arc::new(alone),
        }
    }

    async fn person(&self, distinct_id: &str, properties: Value) {
        sqlx::query(
            "WITH p AS (INSERT INTO persons (team_id, uuid, properties, created_at) \
               VALUES ($1, gen_random_uuid(), $2, now()) RETURNING id) \
             INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
             SELECT $1, $3, id FROM p",
        )
        .bind(self.team.id)
        .bind(properties)
        .bind(distinct_id)
        .execute(&self.context.postgres)
        .await
        .unwrap();
    }

    async fn group(&self, index: i16, key: &str, properties: Value) {
        sqlx::query(
            "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, $2, $3)",
        )
        .bind(self.team.project_id)
        .bind(index)
        .bind(format!("type-{index}"))
        .execute(&self.context.postgres)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO groups (team_id, type_index, group_key, properties, created_at) \
             VALUES ($1, $2, $3, $4, now())",
        )
        .bind(self.team.id)
        .bind(index)
        .bind(key)
        .bind(properties)
        .execute(&self.context.postgres)
        .await
        .unwrap();
    }

    async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let (status, body) = self.fetch(method, path, body).await;
        let text = || String::from_utf8_lossy(&body).into_owned().into();
        (
            status,
            serde_json::from_slice(&body).unwrap_or_else(|_| text()),
        )
    }

    /// The answer as it was sent, which takes much less memory than its values.
    async fn fetch(&self, method: &str, path: &str, body: Value) -> (u16, axum::body::Bytes) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Test {}", self.team.id))
            .body(Body::from(body.to_string()));
        let response = self.router.clone().oneshot(request.unwrap()).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, body)
    }

    async fn ask(&self, path: &str, more: &Value) -> (u16, Value) {
        let mut body =
            json!({"token": self.team.api_token, "distinct_id": "one", "geoip_disable": true});
        for (key, value) in more.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        self.send("POST", path, body).await
    }

    /// Many requests on several threads.
    async fn ask_often(&self, path: &'static str) -> (Vec<(u16, Value)>, u64) {
        // So that the definitions are known, and connections open.
        self.ask(path, &Value::Null).await;
        growth(async {
            let ask = |_| {
                let server = self.clone();
                tokio::spawn(async move { server.ask(path, &Value::Null).await })
            };
            let answers = futures::future::join_all((0..at_once()).map(ask)).await;
            answers.into_iter().map(Result::unwrap).collect()
        })
        .await
    }
}

/// Takes the whole place for heavy requests until it is dropped.
fn everything() -> impl Sized {
    let tiny = vec![json!({"": 0}); 33_000];
    let properties = json!({"a": tiny, "b": "x".repeat(8 << 20)});
    let body = json!({"token": "a", "distinct_id": "b", "person_properties": properties});
    let body = body.to_string().into();
    let request = FlagsRequest::decode(&HeaderMap::new(), None, &body).unwrap();
    request.place().unwrap().unwrap()
}

/// The answer of a flag that could not be computed. SDKs keep their last value then.
fn assert_failed(answer: &Value, flag: &str) {
    assert_eq!(answer["errorsWhileComputingFlags"], true, "{answer}");
    let flag = &answer["flags"][flag];
    assert_eq!(
        (&flag["failed"], &flag["enabled"]),
        (&true.into(), &false.into()),
        "{answer}"
    );
}

fn assert_on(answer: &Value, flag: &str) {
    let flag = &answer["flags"][flag];
    assert_eq!(
        (&flag["failed"], &flag["enabled"]),
        (&Value::Null, &true.into()),
        "{answer}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn what_no_flag_looks_at_takes_no_memory() {
    let filters = condition(filter("person", "plan", "exact", "pro"));
    let server = Server::start(&[("plan", filters)]).await;
    let person = json!({"plan": "pro", "junk": tiny_values()});
    server.person("one", person).await;
    let _nothing_left = everything();
    let (answers, growth) = server.ask_often("/flags/?v=2").await;
    println!("{} requests at once: {growth} MB more", at_once());
    for (status, answer) in answers {
        assert_eq!(status, 200);
        assert_on(&answer, "plan");
        assert_eq!(answer["errorsWhileComputingFlags"], false);
    }
    assert!(growth < 100, "{growth} MB");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn what_flags_look_at_has_a_limit_for_all_together() {
    let flags = [
        (
            "junk",
            condition(filter("person", "junk", "is_set", "is_set")),
        ),
        ("everybody", json!({"groups": [{"properties": []}]})),
    ];
    let server = Server::start(&flags).await;
    server.person("one", json!({"junk": tiny_values()})).await;
    let (answers, growth) = server.ask_often("/flags/?v=2").await;
    let mut right = 0;
    for (status, answer) in answers {
        assert_eq!(status, 200);
        assert_on(&answer, "everybody");
        if answer["errorsWhileComputingFlags"] == false {
            assert_on(&answer, "junk");
            right += 1;
        } else {
            assert_failed(&answer, "junk");
        }
    }
    println!(
        "{} requests at once: {growth} MB more, {right} with every flag",
        at_once()
    );
    assert!(right > 0);
    assert!(growth < 180, "{growth} MB");
    // The place is free again.
    let (_, answer) = server.ask("/flags/?v=2", &Value::Null).await;
    assert_on(&answer, "junk");
}

#[tokio::test]
async fn without_a_place_no_answer_is_wrong() {
    let flags = [
        (
            "junk",
            condition(filter("person", "junk", "is_set", "is_set")),
        ),
        (
            "no-junk",
            condition(filter("person", "junk", "is_not_set", "is_not_set")),
        ),
        ("everybody", json!({"groups": [{"properties": []}]})),
    ];
    let server = Server::start(&flags).await;
    server.person("one", json!({"junk": tiny_values()})).await;
    server.person("two", json!({"junk": "small"})).await;
    let place = everything();
    let (status, answer) = server.ask("/flags/?v=2", &Value::Null).await;
    assert_eq!(status, 200);
    assert_failed(&answer, "junk");
    assert_failed(&answer, "no-junk");
    assert_on(&answer, "everybody");
    let reason = &answer["flags"]["junk"]["reason"];
    assert_eq!(reason["code"], "database_error");
    assert!(
        reason["description"].as_str().unwrap().contains("memory"),
        "{reason}"
    );
    // These have no word for a flag that failed.
    for old in [
        "/flags/?v=1",
        "/decide/?v=1",
        "/decide/?v=2",
        "/decide/?v=3",
    ] {
        assert_eq!(server.ask(old, &Value::Null).await.0, 503, "{old}");
    }
    // Others notice nothing, and neither do those who send the property.
    let (_, answer) = server
        .ask("/flags/?v=2", &json!({"distinct_id": "two"}))
        .await;
    assert_on(&answer, "junk");
    let sent = json!({"person_properties": {"junk": 1}});
    let (_, answer) = server.ask("/flags/?v=2", &sent).await;
    assert_on(&answer, "junk");
    assert_eq!(answer["errorsWhileComputingFlags"], false);

    drop(place);
    let (_, answer) = server.ask("/flags/?v=2", &Value::Null).await;
    assert_on(&answer, "junk");
    let (status, _) = server.ask("/flags/?v=1", &Value::Null).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn groups_count_too() {
    let mut filters = condition(filter("group", "junk", "is_set", "is_set"));
    let second = json!({"key": "junk", "type": "group", "group_type_index": 1,
                        "operator": "is_set", "value": "is_set"});
    let server = Server::start(&[
        ("first", filters.clone()),
        ("both", {
            filters["groups"][0]["properties"]
                .as_array_mut()
                .unwrap()
                .push(second);
            filters
        }),
    ])
    .await;
    server.group(0, "a", json!({"junk": tiny_values()})).await;
    server
        .group(1, "b", json!({"junk": tiny_values(), "other": 1}))
        .await;
    let first = json!({"groups": {"type-0": "a"}});
    let (_, answer) = server.ask("/flags/?v=2", &first).await;
    assert_on(&answer, "first");
    // Too much for one request, also when it is the only one.
    let both = json!({"groups": {"type-0": "a", "type-1": "b"}});
    let ((_, answer), growth) = growth(server.ask("/flags/?v=2", &both)).await;
    assert_failed(&answer, "both");
    assert!(growth < 100, "{growth} MB");
}

#[tokio::test]
async fn people_who_manage_flags_get_no_wrong_answer_either() {
    let filters = condition(filter("person", "junk", "is_set", "is_set"));
    let server = Server::start(&[("junk", filters.clone())]).await;
    server.person("one", json!({"junk": tiny_values()})).await;
    server.person("two", json!({})).await;
    let id: i64 = sqlx::query_scalar("SELECT id FROM feature_flags WHERE team_id = $1")
        .bind(server.team.id)
        .fetch_one(&server.context.postgres)
        .await
        .unwrap();
    let flags = format!("/api/projects/{}/feature_flags", server.team.id);
    let calls = [
        (
            "POST",
            format!("{flags}/user_blast_radius"),
            json!({"condition": filters["groups"][0]}),
        ),
        (
            "POST",
            format!("{flags}/{id}/test_evaluation"),
            json!({"distinct_id": "one"}),
        ),
        (
            "GET",
            format!("{flags}/evaluation_reasons?distinct_id=one"),
            Value::Null,
        ),
    ];
    let place = everything();
    for (method, path, body) in &calls {
        let (status, answer) = server.send(method, path, body.clone()).await;
        assert_eq!(status, 503, "{path}: {answer}");
    }
    drop(place);
    let mut answers = Vec::new();
    for (method, path, body) in calls {
        let (status, answer) = server.send(method, &path, body).await;
        assert_eq!(status, 200, "{path}");
        answers.push(answer);
    }
    assert_eq!(answers[0], json!({"affected": 1, "total": 2}));
    assert_eq!(answers[1]["result"], true);
    assert_eq!(answers[1]["person_properties"]["junk"], tiny_values());
    assert_eq!(answers[2]["junk"]["value"], true);
}

/// Filters that take about 840 bytes of memory for each tiny value.
fn heavy(values: usize) -> Value {
    json!({"groups": [{"properties": [], "sort_key": vec![json!({"": 0}); values]}]})
}

#[tokio::test]
async fn a_list_of_flags_has_a_limit() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let mut flags: Vec<_> = names.map(|name| (name, heavy(18_000))).into();
    let small = condition(filter("person", "plan", "exact", "pro"));
    flags.push(("small", small.clone()));
    let server = Server::start(&flags).await;
    let path = format!("/api/projects/{}/feature_flags", server.team.id);
    let list = format!("{path}?order=key&limit=500");
    let work = futures::future::join_all((0..8).map(|_| server.fetch("GET", &list, Value::Null)));
    let (answers, growth) = growth(work).await;
    println!("8 lists of {} large flags: {growth} MB more", names.len());
    for (status, answer) in answers {
        let answer: Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!((status, &answer["count"]), (200, &json!(9)));
        let flags = answer["results"].as_array().unwrap();
        let keys: Vec<_> = flags.iter().map(|flag| flag["key"].clone()).collect();
        assert_eq!(keys, ["a", "b", "c", "d", "e", "f", "g", "h", "small"]);
        // Two fit, and the small one beside them.
        assert!(flags[1]["filters"] == heavy(18_000));
        for flag in &flags[2..8] {
            assert_eq!(flag["filters"], json!({"$too_large_to_show": true}));
            assert_eq!(flag["broken"], false);
        }
        assert_eq!(flags[8]["filters"], small);
    }
    // All eight at once would take 240 MB.
    assert!(growth < 120, "{growth} MB");

    let (_, answer) = server.send("GET", &list, Value::Null).await;
    let one = format!("{path}/{}", answer["results"][7]["id"]);
    let (status, flag) = server.send("GET", &one, Value::Null).await;
    assert_eq!(status, 200);
    assert!(flag["filters"] == heavy(18_000), "alone it is whole");
    // Who sends back what the list shows loses nothing.
    let shown = json!({"filters": answer["results"][7]["filters"]});
    let (status, _) = server.send("PATCH", &one, shown).await;
    assert_eq!(status, 200);
    let (_, flag) = server.send("GET", &one, Value::Null).await;
    let kept = &flag["filters"]["groups"][0]["sort_key"];
    assert_eq!(kept.as_array().unwrap().len(), 18_000);
}

#[tokio::test]
async fn a_flag_with_too_many_tiny_values_is_not_saved() {
    let server = Server::start(&[]).await;
    let path = format!("/api/projects/{}/feature_flags", server.team.id);
    let flag = |filters: Value| json!({"key": "new", "filters": filters});
    let (status, answer) = server.send("POST", &path, flag(heavy(30_000))).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(answer["attr"], "filters");
    // A long list of ids is an ordinary flag.
    let mut long = condition(filter("person", "id", "exact", ""));
    let ids: Vec<String> = (10_000..60_000).map(|id| id.to_string()).collect();
    long["groups"][0]["properties"][0]["value"] = json!(ids);
    let (status, _) = server.send("POST", &path, flag(long)).await;
    assert_eq!(status, 201);
}

/// Members can store them, but then every request of an SDK would read them.
#[tokio::test]
async fn flags_of_tiny_values_do_not_fill_the_memory() {
    let everybody = |more: Value| json!({"groups": [{"properties": [], "sort_key": more}]});
    let mut tiny = tiny_values();
    tiny.as_array_mut().unwrap().truncate(60_000);
    let names = ["a", "b", "c", "d", "e", "f"];
    let mut flags: Vec<_> = names.map(|name| (name, everybody(tiny.clone()))).into();
    flags.push(("small", everybody(1.into())));
    let server = Server::start(&flags).await;
    let ((status, answer), growth) = growth(server.ask("/flags/?v=2", &Value::Null)).await;
    println!("{} flags of tiny values: {growth} MB more", names.len());
    assert_eq!(status, 200);
    assert_on(&answer, "a");
    assert_on(&answer, "small");
    // SDKs keep the last value of those that are not there.
    assert_eq!(answer["flags"].as_object().unwrap().len(), 2);
    assert_eq!(answer["errorsWhileComputingFlags"], true);
    assert!(growth < 150, "{growth} MB");
}
