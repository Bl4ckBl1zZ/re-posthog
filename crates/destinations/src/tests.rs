//! With the databases of the lane, and a server that plays the other side. Those in `s3`
//! need `tools/s3.sh`.
#![allow(clippy::unwrap_used)]

mod private;
mod providers;
mod s3;

use std::collections::BTreeSet;
use std::sync::Arc;

use app_core::context::Context;
use app_core::event::{CapturedEvent, LogRecord as _};
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::log::{Consumer, Start, Stream};
use app_core::teams::Team;
use app_core::testing::{MemoryBlobs, RecordedJobs, context_with, new_team, seed, team};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{DateTime, TimeZone as _, Utc};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::deliver::Deliver;
use crate::events;
use crate::export;
use crate::internal::InternalEvent;
use crate::reader::{Late, Reader};

struct World {
    context: Context,
    jobs: RecordedJobs,
    team: Team,
    router: Router,
}

impl World {
    async fn new() -> Self {
        let first = context_with(vec![]);
        seed(&first).await;
        let team = new_team(&first).await;
        let mut context = context_with(vec![team.clone(), self::team(1)]);
        let mut config = (*context.config).clone();
        config.allow_private_network = true;
        context.config = Arc::new(config);
        let jobs = RecordedJobs::default();
        context.jobs = Arc::new(jobs.clone());
        let router = crate::routes().split_for_parts().0;
        let router = router.with_state(context.clone());
        let log = &context.log;
        // As at the start of a server: the log forgets what all of its readers have read,
        // and the mirror here never reads, so that a crash can be repeated.
        for consumer in [Consumer::Ingest, Consumer::Destinations, Consumer::Mirror] {
            log.register(Stream::Events, consumer, Start::Oldest)
                .await
                .unwrap();
        }
        Self {
            context,
            jobs,
            team,
            router,
        }
    }

    /// As a server without special settings.
    fn strict(mut self) -> Self {
        let mut config = (*self.context.config).clone();
        config.allow_private_network = false;
        self.context.config = Arc::new(config);
        let router = crate::routes().split_for_parts().0;
        self.router = router.with_state(self.context.clone());
        self
    }

    async fn call(&self, who: &str, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/projects/{}/{path}", self.team.id))
            .header("authorization", who)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        let status = answer.status();
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    async fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        let who = format!("Test {}", self.team.id);
        let (status, body) = self.call(&who, method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {body}");
        body
    }

    /// Puts events into the log, and into ClickHouse as ingestion does.
    async fn send(&self, names: &[&str], stored: bool) -> Vec<Uuid> {
        self.send_with(names, stored, r#"{"$browser":"Firefox"}"#)
            .await
    }

    async fn send_with(&self, names: &[&str], stored: bool, properties: &str) -> Vec<Uuid> {
        let mut records = vec![];
        let mut rows = String::new();
        let mut uuids = vec![];
        for name in names {
            let event = CapturedEvent {
                token: self.team.api_token.clone(),
                uuid: Uuid::new_v4(),
                event: (*name).into(),
                distinct_id: "ann".into(),
                timestamp: Utc::now(),
                received_at: Utc::now(),
                sent_at: None,
                ip: None,
                historical_migration: false,
                skip_person_processing: false,
                properties: serde_json::from_str(properties).unwrap(),
            };
            let time = event.timestamp.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            let row = json!({"team_id": self.team.id, "uuid": event.uuid, "event": name,
                "distinct_id": "ann", "timestamp": time,
                "created_at": time, "properties": event.properties.get(),
                "person_id": Uuid::from_u128(5), "person_properties": r#"{"name":"Ann"}"#,
                "version": 1});
            rows += &format!("{row}\n");
            uuids.push(event.uuid);
            records.push(event.encode().unwrap());
        }
        if stored {
            self.context
                .clickhouse
                .statement(
                    "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, \
                    properties, person_id, person_properties, version) FORMAT JSONEachRow",
                )
                .setting("max_partitions_per_insert_block", 0)
                .insert(rows.into(), None)
                .await
                .unwrap();
        }
        let log = &self.context.log;
        log.append(Stream::Events, records).await.unwrap();
        uuids
    }

    async fn ingested(&self) {
        let log = &self.context.log;
        let end = log.bounds(Stream::Events).await.unwrap().end;
        log.commit(Stream::Events, Consumer::Ingest, end)
            .await
            .unwrap();
    }

    fn take_jobs(&self) -> Vec<NewJob> {
        std::mem::take(&mut *self.jobs.0.lock().unwrap())
    }

    async fn deliver(&self, id: &Value) {
        let job = Deliver.run(
            &self.context,
            json!({"destination": id}),
            CancellationToken::new(),
        );
        job.await.unwrap();
    }

    async fn statuses(&self, id: &Value) -> Vec<String> {
        let path = format!("destinations/{}/deliveries", id.as_str().unwrap());
        let page = self.ok("GET", &path, Value::Null).await;
        let rows = page["results"].as_array().unwrap();
        rows.iter()
            .map(|row| row["status"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn webhook(server: &MockServer) -> Value {
    json!({"name": "Hook", "template_id": "webhook",
        "inputs": {"url": format!("{}/hook", server.uri()), "secret_headers": {"X-Key": "s3cret"},
            "body": {"what": "{event.event}", "who": "{person.name}"}},
        "filters": {"events": [{"id": "paid"}]}})
}

#[tokio::test]
async fn an_event_that_matches_is_sent_once() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/hook"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let id = world.ok("POST", "destinations", webhook(&server)).await["id"].clone();

    let mut reader = Reader::new(world.context.clone());
    world.send(&["viewed", "paid"], true).await;
    let position = async || {
        let log = &world.context.log;
        let position = log.position(Stream::Events, Consumer::Destinations).await;
        position.unwrap().committed
    };
    reader.step(false).await.unwrap();
    assert_eq!(position().await, 0, "ingestion has not stored it yet");
    world.ingested().await;
    reader.step(false).await.unwrap();
    assert_eq!(position().await, 2);
    assert_eq!(world.take_jobs().len(), 1);

    // As after a crash: the same events again.
    let log = &world.context.log;
    log.reset(Stream::Events, Consumer::Destinations, Start::Oldest)
        .await
        .unwrap();
    reader.step(false).await.unwrap();
    world.deliver(&id).await;
    world.deliver(&id).await;
    assert_eq!(world.statuses(&id).await, ["sent"]);
    let received = server.received_requests().await.unwrap();
    assert_eq!(received[0].headers["x-key"], "s3cret");
    let body: Value = received[0].body_json().unwrap();
    assert_eq!(body, json!({"what": "paid", "who": "Ann"}));
}

/// Everybody can send events of many megabytes, so they are not all in memory at once.
#[tokio::test]
async fn large_events_are_loaded_one_after_the_other() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(4)
        .mount(&server)
        .await;
    let id = world.ok("POST", "destinations", webhook(&server)).await["id"].clone();
    let large = json!({"text": "x".repeat(5 << 20)}).to_string();
    let mut uuids = world.send(&["paid"], true).await;
    for _ in 0..3 {
        uuids.extend(world.send_with(&["paid"], true, &large).await);
    }
    let gone = Uuid::new_v4();
    let refs = uuids.iter().chain([&gone]).map(|uuid| events::EventRef {
        uuid: *uuid,
        event: "paid".into(),
        timestamp: Utc::now(),
    });
    let refs: Vec<_> = refs.collect();
    let loaded = events::load(&world.context.clickhouse, world.team.id, &refs).await;
    let loaded = loaded.unwrap();
    assert_eq!((loaded.events.len(), loaded.left.len()), (2, 2));
    assert!(!loaded.left.contains(&gone));
    let text = |uuid| {
        loaded.events[uuid].read().properties["text"]
            .as_str()
            .unwrap()
            .len()
    };
    assert_eq!(text(&uuids[1]), 5 << 20);

    world.ingested().await;
    let mut reader = Reader::new(world.context.clone());
    let log = &world.context.log;
    let end = log.bounds(Stream::Events).await.unwrap().end;
    while log
        .position(Stream::Events, Consumer::Destinations)
        .await
        .unwrap()
        .committed
        < end
    {
        reader.step(false).await.unwrap();
    }
    world.deliver(&id).await;
    assert_eq!(world.statuses(&id).await, ["sent"; 4]);
}

/// Reads what is stored for destinations, and sends it.
async fn send_all(world: &World, ids: &[&Value]) {
    world.ingested().await;
    let mut reader = Reader::new(world.context.clone());
    reader.step(false).await.unwrap();
    for id in ids {
        world.deliver(id).await;
    }
}

/// An event of 1 MB can need 100 MB as values.
#[tokio::test]
async fn an_event_with_too_many_values_is_not_sent_and_says_so() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let mut by_property = webhook(&server);
    by_property["filters"] = json!({"events": [{"id": "paid"}], "properties": [
        {"key": "plan", "type": "event", "operator": "exact", "value": "pro"}]});
    let mut other = webhook(&server);
    other["filters"] = json!({"events": [{"id": "other"}]});
    let mut ids = vec![];
    for new in [webhook(&server), by_property, other] {
        ids.push(world.ok("POST", "destinations", new).await["id"].clone());
    }
    let values = vec![r#"{"":1}"#; 140_000].join(",");
    let heavy = format!(r#"{{"plan":"pro","a":[{values}]}}"#);
    assert!(heavy.len() < 1_000_000);
    world.send_with(&["paid"], true, &heavy).await;
    world.send_with(&["paid"], true, r#"{"plan":"pro"}"#).await;
    send_all(&world, &ids.iter().collect::<Vec<_>>()).await;

    for id in &ids[..2] {
        let path = format!("destinations/{}/deliveries", id.as_str().unwrap());
        let page = world.ok("GET", &path, Value::Null).await;
        let rows = page["results"].as_array().unwrap();
        let mut found: Vec<_> = rows
            .iter()
            .map(|row| (row["status"].as_str().unwrap(), row["error"].as_str()))
            .collect();
        found.sort_unstable();
        assert_eq!(found[0], ("sent", None));
        assert_eq!(found[1].0, "skipped");
        assert!(found[1].1.unwrap().contains("too much memory"));
        // Nobody can switch a destination off with such events.
        let failures: i32 = sqlx::query_scalar("SELECT failures FROM destinations WHERE id = $1")
            .bind(id.as_str().unwrap().parse::<Uuid>().unwrap())
            .fetch_one(&world.context.postgres)
            .await
            .unwrap();
        assert_eq!(failures, 0);
    }
    assert!(world.statuses(&ids[2]).await.is_empty());
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

/// Long stacks and long talks with a model come as they are.
#[tokio::test]
async fn large_events_are_sent_as_they_are() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let mut hook = webhook(&server);
    hook["inputs"]["body"] = json!({"properties": "{event.properties}", "person": "{person}"});
    let id = world.ok("POST", "destinations", hook).await["id"].clone();
    let frame = |n: usize| {
        json!({"raw_id": format!("{n}/0"), "mangled_name": "f", "resolved_name": "run", "line": n,
            "column": 7, "source": "src/a \"b\" \\.ts", "in_app": true, "lang": "javascript",
            "resolved": true, "synthetic": false, "suspicious": false})
    };
    let frames: Vec<_> = (0..2_000).map(frame).collect();
    let stack =
        json!({"$exception_list": [{"type": "TypeError", "stacktrace": {"frames": frames}}]});
    let message =
        |n| json!({"role": "user", "content": format!("{n} {}", "\u{e4}\n\"".repeat(500))});
    let talk = json!({"$ai_input": (0..1_000).map(message).collect::<Vec<_>>()});
    for properties in [&stack, &talk] {
        world
            .send_with(&["paid"], true, &properties.to_string())
            .await;
    }
    send_all(&world, &[&id]).await;
    assert_eq!(world.statuses(&id).await, ["sent"; 2]);
    let requests = server.received_requests().await.unwrap();
    let bodies: Vec<Value> = requests
        .iter()
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    for properties in [stack, talk] {
        let sent = bodies.iter().find(|body| body["properties"] == properties);
        assert_eq!(
            sent.unwrap()["person"]["properties"],
            json!({"name": "Ann"})
        );
    }
}

#[tokio::test]
async fn failures_are_tried_again_and_then_switch_it_off() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(503).set_body_string("busy"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let view = world.ok("POST", "destinations", webhook(&server)).await;
    let id = view["id"].clone();
    let uuid: Uuid = id.as_str().unwrap().parse().unwrap();
    let mut reader = Reader::new(world.context.clone());
    world.send(&["paid"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    world.take_jobs();

    world.deliver(&id).await;
    assert_eq!(world.statuses(&id).await, ["pending"]);
    let next = world.take_jobs().pop().unwrap().run_at.unwrap();
    assert!(next > Utc::now() + chrono::Duration::seconds(5));
    let pool = &world.context.postgres;
    let due = "UPDATE destination_deliveries SET next_at = now() WHERE destination_id = $1";
    sqlx::query(due).bind(uuid).execute(pool).await.unwrap();
    // It has failed for long already.
    let long = "UPDATE destinations SET failures = 49, failing_since = now() - interval '2 hours'
        WHERE id = $1";
    sqlx::query(long).bind(uuid).execute(pool).await.unwrap();
    world.deliver(&id).await;
    assert_eq!(
        world.statuses(&id).await,
        ["failed"],
        "404 is not tried again"
    );
    let path = format!("destinations/{}", id.as_str().unwrap());
    let off = world.ok("GET", &path, Value::Null).await;
    assert_eq!(off["enabled"], false);
    assert!(
        off["disabled_reason"]
            .as_str()
            .unwrap()
            .contains("50 attempts")
    );

    let retry = format!("{path}/deliveries/retry");
    let who = format!("Test {}", world.team.id);
    let refused = world.call(&who, "POST", &retry, json!({})).await;
    assert_eq!(refused.0, StatusCode::CONFLICT);
    let on = world.ok("PATCH", &path, json!({"enabled": true})).await;
    assert_eq!(
        (&on["failures"], &on["disabled_reason"]),
        (&json!(0), &Value::Null)
    );
    assert_eq!(world.ok("POST", &retry, json!({})).await["count"], 1);
    assert_eq!(world.statuses(&id).await, ["pending"]);
}

/// A chat service cannot tell a second message from the first, a webhook can.
#[tokio::test]
async fn what_may_have_arrived_is_repeated_only_with_an_id() {
    let world = World::new().await;
    let server = MockServer::start().await;
    let answer = |status| ResponseTemplate::new(status);
    Mock::given(path("/hook"))
        .respond_with(answer(502))
        .mount(&server)
        .await;
    Mock::given(path("/busy"))
        .respond_with(answer(503))
        .mount(&server)
        .await;
    let chat = |place: &str| {
        json!({"name": place, "template_id": "slack",
            "inputs": {"url": format!("{}/{place}", server.uri()), "text": "{event.event}"}})
    };
    let mut ids = vec![];
    for new in [webhook(&server), chat("hook"), chat("busy")] {
        ids.push(world.ok("POST", "destinations", new).await["id"].clone());
    }
    world.send(&["paid"], true).await;
    world.ingested().await;
    let mut reader = Reader::new(world.context.clone());
    reader.step(false).await.unwrap();
    for id in &ids {
        world.deliver(id).await;
    }
    assert_eq!(world.statuses(&ids[0]).await, ["pending"]);
    assert_eq!(
        world.statuses(&ids[1]).await,
        ["failed"],
        "502: it may have arrived"
    );
    assert_eq!(
        world.statuses(&ids[2]).await,
        ["pending"],
        "503: it surely did not"
    );

    // The server stopped after an attempt had begun.
    let begun = "UPDATE destination_deliveries SET status = 'pending', attempts = 1, error = NULL,
        next_at = now() WHERE destination_id = ANY($1)";
    let uuids: Vec<Uuid> = ids
        .iter()
        .map(|id| id.as_str().unwrap().parse().unwrap())
        .collect();
    let pool = &world.context.postgres;
    sqlx::query(begun).bind(uuids).execute(pool).await.unwrap();
    let before = server.received_requests().await.unwrap().len();
    for id in &ids {
        world.deliver(id).await;
    }
    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), before + 1, "only the webhook");
    assert_eq!(
        received[0].headers["webhook-id"],
        received[before].headers["webhook-id"]
    );
    assert_eq!(world.statuses(&ids[2]).await, ["failed"]);
}

#[tokio::test]
async fn an_event_that_ingestion_dropped_is_not_sent() {
    let mut world = World::new().await;
    let directory = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let mut config = (*world.context.config).clone();
    config.data_dir.clone_from(&directory);
    world.context.config = Arc::new(config);
    let server = MockServer::start().await;
    let id = world.ok("POST", "destinations", webhook(&server)).await["id"].clone();
    let mut reader = Reader::new(world.context.clone());
    // Before ingestion is open, nobody knows whether something is set aside.
    world.send(&["paid"], false).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    assert_eq!(world.take_jobs()[0].kind, "destinations.late");

    let options = app_ingest::Options::default();
    app_ingest::Consumer::open(world.context.clone(), options).await;
    world.send(&["paid"], false).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    assert!(world.statuses(&id).await.is_empty() && world.take_jobs().is_empty());
    // If the reader cannot go on, the events are left to a job.
    world.send(&["paid"], false).await;
    world.ingested().await;
    reader.step(true).await.unwrap();
    assert_eq!(world.take_jobs()[0].kind, "destinations.late");
    let _ = std::fs::remove_dir_all(directory);
}

/// The reader comes to it while its source map is loaded, and it is not stored yet.
#[tokio::test]
async fn an_exception_that_waited_is_sent_once() {
    let mut world = World::new().await;
    let directory = std::env::temp_dir().join(Uuid::new_v4().to_string());
    let mut config = (*world.context.config).clone();
    config.data_dir.clone_from(&directory);
    world.context.config = Arc::new(config);
    world.context.blobs = Arc::new(MemoryBlobs::default());
    let server = MockServer::start().await;
    Mock::given(path("/a.js"))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(2)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let mut new = webhook(&server);
    new["filters"] = json!({"events": [{"id": "$exception"}]});
    let id = world.ok("POST", "destinations", new).await["id"].clone();
    let sent = async || {
        world.deliver(&id).await;
        let all = server.received_requests().await.unwrap();
        all.iter()
            .filter(|one| one.method.as_str() == "POST")
            .count()
    };

    let frame = json!({"platform": "web:javascript", "function": "a", "lineno": 1, "colno": 1,
        "filename": format!("{}/a.js", server.uri())});
    let properties = json!({"$exception_list": [{"type": "E", "value": "v",
        "stacktrace": {"type": "raw", "frames": [frame]}}]});
    world
        .send_with(&["$exception"], false, &properties.to_string())
        .await;
    let options = app_ingest::Options {
        interval: std::time::Duration::ZERO,
        gather: std::time::Duration::ZERO,
        ..app_ingest::Options::default()
    };
    let mut ingestion = app_ingest::Consumer::open(world.context.clone(), options).await;
    let log = world.context.log.clone();
    let waiting = async || app_ingest::metrics(&*log).await.exceptions_waiting;
    ingestion.step().await;
    assert_eq!(waiting().await, 1);
    Reader::new(world.context.clone())
        .step(false)
        .await
        .unwrap();
    let jobs = world.take_jobs();
    let late: Vec<_> = jobs
        .iter()
        .filter(|job| job.kind == "destinations.late")
        .collect();
    assert_eq!(late.len(), 1);
    let run = async || {
        let stop = CancellationToken::new();
        Late.run(&world.context, late[0].payload.clone(), stop)
            .await
    };
    assert!(matches!(run().await, Err(JobError::Retry(_))));
    assert_eq!(sent().await, 0);

    while waiting().await > 0 {
        ingestion.step().await;
    }
    for _ in 0..2 {
        run().await.unwrap();
        assert_eq!(sent().await, 1);
    }
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn a_new_error_goes_only_to_those_who_chose_it() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let name = "$error_tracking_issue_created";
    let make = async |filters: Value| {
        let mut new = webhook(&server);
        new["filters"] = filters;
        new["inputs"]["body"] = json!({"who": "{person.name}", "url": "{event.url}",
            "what": "{event.properties.name}"});
        world.ok("POST", "destinations", new).await["id"].clone()
    };
    let chosen = make(json!({"events": [{"id": "paid"}, {"id": name}]})).await;
    let everything = make(json!({})).await;
    let all_events = make(json!({"events": [{"id": null}]})).await;
    let other = make(json!({"events": [{"id": "$error_tracking_issue_spiking"}]})).await;
    let not_this = make(
        json!({"events": [{"id": name}], "properties": [{"type": "event",
        "key": "name", "operator": "exact", "value": "RangeError"}]}),
    )
    .await;

    // From outside, with the token that everybody can see.
    world.send(&[name], true).await;
    world.ingested().await;
    let mut reader = Reader::new(world.context.clone());
    reader.step(false).await.unwrap();
    assert!(world.statuses(&chosen).await.is_empty(), "forged");
    world.take_jobs();

    let payload = json!({"team_id": world.team.id, "uuid": Uuid::now_v7(), "event": name,
        "timestamp": Utc::now(), "distinct_id": "i1",
        "properties": {"name": "TypeError", "fingerprint": "a b"}});
    let run = async |payload: Value| {
        let stop = CancellationToken::new();
        InternalEvent.run(&world.context, payload, stop).await
    };
    run(payload.clone()).await.unwrap();
    run(payload.clone()).await.unwrap();
    for id in [&everything, &all_events, &other, &not_this] {
        assert!(world.statuses(id).await.is_empty());
    }
    world.deliver(&chosen).await;
    assert_eq!(world.statuses(&chosen).await, ["sent"]);
    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let body: Value = received[0].body_json().unwrap();
    assert_eq!(
        (&body["who"], &body["what"]),
        (&Value::Null, &json!("TypeError"))
    );
    let page = format!(
        "/project/{}/error_tracking/i1?fingerprint=a%20b",
        world.team.id
    );
    assert!(body["url"].as_str().unwrap().ends_with(&page), "{body}");

    // Another project's destinations never see it, and wrong payloads are not tried again.
    let mut elsewhere = payload.clone();
    (elsewhere["team_id"], elsewhere["uuid"]) = (1.into(), json!(Uuid::now_v7()));
    run(elsewhere).await.unwrap();
    assert_eq!(world.statuses(&chosen).await.len(), 1);
    let mut unknown = payload;
    unknown["event"] = "paid".into();
    for wrong in [unknown, json!({"team_id": world.team.id})] {
        assert!(matches!(run(wrong).await, Err(JobError::Fatal(_))));
    }

    let test = json!({"template_id": "webhook", "inputs": webhook(&server)["inputs"],
        "filters": {"events": [{"id": name}]}});
    let result = world.ok("POST", "destinations/test", test).await;
    assert_eq!(
        (&result["event"], &result["is_example"]),
        (&json!(name), &json!(true))
    );
}

#[tokio::test]
async fn secrets_are_hidden_and_stay_with_their_server() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("thanks"))
        .mount(&server)
        .await;
    let made = world.ok("POST", "destinations", webhook(&server)).await;
    assert_eq!(made["inputs"]["secret_headers"], json!({"secret": true}));
    assert!(!made.to_string().contains("s3cret"));
    let path = format!("destinations/{}", made["id"].as_str().unwrap());

    let mut inputs = made["inputs"].clone();
    inputs["body"] = json!({"new": 1});
    let test = json!({"id": made["id"], "template_id": "webhook", "inputs": inputs});
    let result = world.ok("POST", "destinations/test", test.clone()).await;
    assert_eq!(
        (&result["ok"], &result["answer"]),
        (&json!(true), &json!("thanks"))
    );
    assert_eq!(result["is_example"], true);
    let received = server.received_requests().await.unwrap();
    assert_eq!(received[0].headers["x-key"], "s3cret");

    world.ok("PATCH", &path, json!({"inputs": inputs})).await;
    let who = format!("Test {}", world.team.id);
    inputs["url"] = "https://elsewhere.example/hook".into();
    let mut moved = test;
    moved["inputs"] = inputs.clone();
    for (method, path, body) in [
        ("PATCH", path.as_str(), json!({"inputs": inputs})),
        ("POST", "destinations/test", moved),
    ] {
        let (status, body) = world.call(&who, method, path, body).await;
        assert_eq!(
            (status, &body["attr"]),
            (StatusCode::BAD_REQUEST, &json!("inputs.url"))
        );
    }
}

/// PostHog's paths end in a slash.
#[tokio::test]
async fn paths_work_with_and_without_a_slash() {
    let world = World::new().await;
    for path in ["destination_templates", "destinations", "batch_exports"] {
        let plain = world.ok("GET", path, Value::Null).await;
        assert_eq!(
            world.ok("GET", &format!("{path}/"), Value::Null).await,
            plain
        );
    }
}

#[tokio::test]
async fn what_is_left_out_is_as_in_an_empty_form() {
    let world = World::new().await;
    let new = json!({"name": "Hook", "template_id": "webhook",
        "inputs": {"url": "https://a.example/x", "headers": null}});
    let made = world.ok("POST", "destinations", new).await;
    assert_eq!(made["inputs"]["method"], "POST");
    assert_eq!(
        made["inputs"]["body"],
        json!({"event": "{event}", "person": "{person}"})
    );
    assert!(made["inputs"]["headers"].is_null(), "empty on purpose");

    // A change says all of them, so nothing comes back.
    let path = format!("destinations/{}", made["id"].as_str().unwrap());
    let change = json!({"inputs": {"url": "https://a.example/x"}});
    let changed = world.ok("PATCH", &path, change).await;
    assert!(changed["inputs"]["body"].is_null());
}

#[tokio::test]
async fn who_may_do_what() {
    let world = World::new().await;
    let server = MockServer::start().await;
    let made = world.ok("POST", "destinations", webhook(&server)).await;
    let one = format!("destinations/{}", made["id"].as_str().unwrap());
    let bucket = json!({"name": "a", "interval": "hour", "format": "jsonl", "bucket": "b",
        "access_key_id": "k", "secret_access_key": "s3cret"});
    let export = world.ok("POST", "batch_exports", bucket.clone()).await;
    assert!(!export.to_string().contains("s3cret"));
    let one_export = format!("batch_exports/{}", export["id"].as_str().unwrap());
    let mine = world.team.id;
    for (method, path, body) in [
        ("GET", "destinations".to_owned(), json!({})),
        ("POST", "destinations".into(), webhook(&server)),
        ("GET", "destination_templates".into(), json!({})),
        ("PATCH", one.clone(), json!({"name": "x"})),
        ("GET", format!("{one}/deliveries"), json!({})),
        ("POST", format!("{one}/deliveries/retry"), json!({})),
        ("GET", format!("{one}/metrics"), json!({})),
        ("POST", "destinations/sample".into(), json!({})),
        ("POST", format!("{one}/duplicate"), json!({})),
        ("POST", format!("{one}/restore"), json!({})),
        ("DELETE", one.clone(), json!({})),
        ("GET", format!("{one_export}/metrics"), json!({})),
        ("GET", format!("{one_export}/backfills"), json!({})),
        (
            "POST",
            format!("{one_export}/backfills/1/cancel"),
            json!({}),
        ),
        ("POST", format!("{one_export}/runs/1/retry"), json!({})),
        ("POST", format!("{one_export}/runs/1/cancel"), json!({})),
        ("POST", format!("{one_export}/restore"), json!({})),
        ("GET", one_export.clone(), json!({})),
        ("POST", "batch_exports".into(), bucket),
        ("GET", format!("{one_export}/runs"), json!({})),
        ("DELETE", one_export.clone(), json!({})),
    ] {
        let status = async |who: String| world.call(&who, method, &path, body.clone()).await.0;
        assert_eq!(
            status(String::new()).await,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            status("Test 1".into()).await,
            StatusCode::NOT_FOUND,
            "{method} {path}"
        );
        if method != "GET" {
            let readonly = format!("Test {mine} readonly");
            assert_eq!(
                status(readonly).await,
                StatusCode::FORBIDDEN,
                "{method} {path}"
            );
        }
    }
    // The id of another project's destination.
    let other = Request::builder()
        .uri(format!("/api/projects/1/{one}"))
        .header("authorization", "Test 1")
        .body(Body::empty())
        .unwrap();
    let answer = world.router.clone().oneshot(other).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);

    let who = format!("Test {mine}");
    for (method, path, body, attr) in [
        (
            "POST",
            "destinations",
            json!({"name": "", "template_id": "webhook"}),
            "name",
        ),
        (
            "POST",
            "destinations",
            json!({"name": "a", "template_id": "fax"}),
            "template_id",
        ),
        (
            "POST",
            "destinations",
            json!({"name": "a", "template_id": "webhook"}),
            "inputs.url",
        ),
        (
            "PATCH",
            one.as_str(),
            json!({"filters": {"properties": [{"type": "hogql"}]}}),
            "filters",
        ),
        (
            "POST",
            "batch_exports",
            json!({"name": "a", "interval": "year"}),
            "interval",
        ),
        (
            "PATCH",
            one_export.as_str(),
            json!({"bucket": "other"}),
            "access_key_id",
        ),
        (
            "PATCH",
            one_export.as_str(),
            json!({"prefix": "../x"}),
            "prefix",
        ),
    ] {
        let (status, body) = world.call(&who, method, path, body).await;
        assert_eq!(
            (status, &body["attr"]),
            (StatusCode::BAD_REQUEST, &json!(attr)),
            "{body}"
        );
    }
    let (status, _) = world.call(&who, "DELETE", &one, json!({})).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = world.call(&who, "GET", &one, json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

fn hour(hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, hour, 0, 0).unwrap()
}

/// Plays S3 for one upload in parts.
async fn mock_s3(server: &MockServer) {
    let answer = |body: &str| ResponseTemplate::new(200).set_body_string(body);
    let started = answer(
        "<InitiateMultipartUploadResult><UploadId>u1</UploadId></InitiateMultipartUploadResult>",
    );
    Mock::given(method("POST"))
        .and(wiremock::matchers::query_param_is_missing("uploadId"))
        .respond_with(started)
        .mount(server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(200).insert_header("ETag", "\"e\""))
        .mount(server)
        .await;
    let done = "<CompleteMultipartUploadResult><ETag>e</ETag></CompleteMultipartUploadResult>";
    Mock::given(method("POST"))
        .and(wiremock::matchers::query_param("uploadId", "u1"))
        .respond_with(answer(done))
        .mount(server)
        .await;
}

#[tokio::test]
async fn an_hour_becomes_a_file() {
    let world = World::new().await;
    let server = MockServer::start().await;
    mock_s3(&server).await;
    let uuids = world.send(&["paid", "viewed", "secret"], true).await;
    let now = Utc::now();
    for format in ["jsonl", "parquet"] {
        let made = world
            .ok(
                "POST",
                "batch_exports",
                json!({"name": format, "interval": "hour", "format": format, "bucket": "files",
                    "endpoint": server.uri(), "prefix": "events", "access_key_id": "k",
                    "secret_access_key": "s", "exclude_events": ["secret"]}),
            )
            .await;
        let id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
        let row = row(&world, id).await;
        let day = chrono::Duration::days(1);
        let written = export::write(
            &world.context,
            &row,
            (now - day, now + day),
            export::PART_ROWS,
            &CancellationToken::new(),
            &mut vec![],
        )
        .await;
        let written = written.unwrap();
        assert_eq!(written.rows, 2);
        let requests = server.received_requests().await.unwrap();
        let file = requests
            .iter()
            .rfind(|it| it.method.as_str() == "PUT")
            .unwrap();
        assert_eq!(file.url.path(), format!("/files/{}", written.file));
        assert_eq!(file.body.len() as u64, written.bytes);
        if format == "parquet" {
            assert!(file.body.starts_with(b"PAR1") && file.body.ends_with(b"PAR1"));
            continue;
        }
        let mut text = String::new();
        let mut reader = flate2::read::GzDecoder::new(file.body.as_slice());
        std::io::Read::read_to_string(&mut reader, &mut text).unwrap();
        let rows: Vec<Value> = text
            .lines()
            .map(|it| serde_json::from_str(it).unwrap())
            .collect();
        let row = rows.iter().find(|row| row["event"] == "paid").unwrap();
        assert_eq!(row["uuid"], uuids[0].to_string());
        assert_eq!(row["team_id"], world.team.id.0);
        assert_eq!(row["properties"], r#"{"$browser":"Firefox"}"#);
    }
}

#[tokio::test]
async fn many_events_are_exported_in_parts() {
    let world = World::new().await;
    let server = MockServer::start().await;
    mock_s3(&server).await;
    let uuids: Vec<Uuid> = (0..5).map(|_| Uuid::new_v4()).collect();
    // Received in three different minutes: 2, 2 and 1.
    let rows = uuids.iter().enumerate().map(|(index, uuid)| {
        let received = hour(9) + chrono::Duration::minutes(index as i64 / 2 * 7);
        let received = received.format("%Y-%m-%d %H:%M:%S").to_string();
        let row = json!({"team_id": world.team.id, "uuid": uuid, "event": "paid",
            "distinct_id": "ann", "timestamp": received, "created_at": received,
            "properties": "{}", "person_id": Uuid::from_u128(5), "person_properties": "{}",
            "version": 1});
        format!("{row}\n")
    });
    let rows = rows.collect::<String>();
    // Twice, as after a power cut that took the tokens of inserts from ClickHouse.
    for _ in 0..2 {
        let insert = world.context.clickhouse.statement(
            "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, \
            properties, person_id, person_properties, version) FORMAT JSONEachRow",
        );
        let insert = insert.setting("insert_deduplicate", 0);
        insert.insert(rows.clone().into(), None).await.unwrap();
    }
    let latest = crate::events::latest(&world.context.clickhouse, world.team.id, None);
    assert!(latest.await.unwrap().len() <= 5);
    for (format, files) in [("jsonl", 1), ("parquet", 3)] {
        let new = json!({"name": format, "interval": "hour", "format": format, "bucket": "files",
            "endpoint": server.uri(), "access_key_id": "k", "secret_access_key": "s"});
        let made = world.ok("POST", "batch_exports", new).await;
        let row = row(&world, made["id"].as_str().unwrap().parse().unwrap()).await;
        let before = server.received_requests().await.unwrap().len();
        let stop = CancellationToken::new();
        let (span, mut finished) = ((hour(9), hour(10)), vec![]);
        let written = export::write(&world.context, &row, span, 2, &stop, &mut finished).await;
        assert_eq!(finished.len(), files, "{finished:?}");
        // Of events that are stored, and there are more of these until ClickHouse merges them.
        assert!((5..=10).contains(&written.unwrap().rows));
        let requests = server.received_requests().await.unwrap().split_off(before);
        let sent: Vec<_> = requests
            .iter()
            .filter(|it| it.method.as_str() == "PUT")
            .collect();
        assert_eq!(sent.len(), files);
        let paths: BTreeSet<_> = sent.iter().map(|it| it.url.path()).collect();
        assert_eq!(paths.len(), files, "{paths:?}");
        if format == "jsonl" {
            let mut text = String::new();
            let mut reader = flate2::read::GzDecoder::new(sent[0].body.as_slice());
            std::io::Read::read_to_string(&mut reader, &mut text).unwrap();
            let found: BTreeSet<String> = text
                .lines()
                .map(|it| serde_json::from_str::<Value>(it).unwrap()["uuid"].to_string())
                .collect();
            let all = uuids.iter().map(|uuid| json!(uuid).to_string()).collect();
            assert_eq!((text.lines().count(), found), (5, all));
        }
    }
}

#[tokio::test]
async fn runs_follow_the_clock() {
    let world = World::new().await;
    let new = json!({"name": "a", "interval": "hour", "format": "parquet", "bucket": "b",
        "access_key_id": "k", "secret_access_key": "s"});
    let made = world.ok("POST", "batch_exports", new).await;
    let path = format!("batch_exports/{}", made["id"].as_str().unwrap());
    let id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    let pool = &world.context.postgres;
    let from = "UPDATE batch_exports SET exported_until = $2 WHERE id = $1";
    let from = sqlx::query(from).bind(id).bind(hour(10));
    from.execute(pool).await.unwrap();
    // The third hour has just ended, and its last events can still be on their way.
    let now = hour(13) + chrono::Duration::seconds(30);
    export::schedule(&world.context, now).await.unwrap();
    export::schedule(&world.context, now).await.unwrap();
    let runs = async || {
        let page = world.ok("GET", &format!("{path}/runs"), Value::Null).await;
        let runs = page["results"].as_array().unwrap().iter();
        runs.map(|run| run["data_from"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(runs().await, [json!(hour(11)), json!(hour(10))]);
    let again = json!({"from": hour(9), "to": hour(11)});
    let started = world.ok("POST", &format!("{path}/runs"), again).await;
    assert_eq!(started["runs"], 2);
    assert_eq!(runs().await.len(), 3);
    let names = export::file_name(
        &export::Export {
            prefix: "/x/".into(),
            ..row(&world, id).await
        },
        hour(9),
        hour(10),
    );
    assert_eq!(
        names,
        "x/2026/12/22/09/2026-12-22T09-00-00Z--2026-12-22T10-00-00Z.parquet"
    );
}

/// A day in Berlin has 25 hours in October and 23 in March, and a week begins where it should.
#[tokio::test]
async fn days_and_weeks_follow_the_clock_of_a_zone() {
    let world = World::new().await;
    let new = json!({"name": "a", "interval": "day", "format": "jsonl", "bucket": "b",
        "timezone": "Europe/Berlin", "start_hour": 2, "compression": "none",
        "access_key_id": "k", "secret_access_key": "s"});
    let made = world.ok("POST", "batch_exports", new).await;
    let mut export = row(&world, made["id"].as_str().unwrap().parse().unwrap()).await;
    let time = |text: &str| -> DateTime<Utc> { text.parse().unwrap() };
    let start = time("2026-10-24T00:00:00Z");
    assert_eq!(export.floor(time("2026-10-24T23:59:59Z")), start);
    assert_eq!(export.floor(start), start);
    assert_eq!(export.next(start), time("2026-10-25T00:00:00Z"));
    assert_eq!(
        export.next(time("2026-10-25T00:00:00Z")),
        time("2026-10-26T01:00:00Z")
    );
    // The hour from two to three is left out that night.
    let spring = time("2027-03-28T01:00:00Z");
    assert_eq!(export.next(time("2027-03-27T12:00:00Z")), spring);
    assert_eq!(export.next(spring), time("2027-03-29T00:00:00Z"));
    let name = export::file_name(&export, start, export.next(start));
    assert!(name.ends_with("2026-10-25T00-00-00Z.jsonl"), "{name}");

    (export.interval, export.start_day) = ("week".into(), 1);
    // The 24th is a Thursday, and weeks begin on Mondays.
    let monday = time("2026-12-21T01:00:00Z");
    assert_eq!(export.floor(time("2026-12-24T12:00:00Z")), monday);
    assert_eq!(
        export.floor(time("2026-12-21T00:59:59Z")),
        time("2026-12-14T01:00:00Z")
    );
    assert_eq!(export.next(monday), time("2026-12-28T01:00:00Z"));
}

#[tokio::test]
async fn an_export_ends_and_its_backfills_can_be_followed_and_stopped() {
    let world = World::new().await;
    let new = json!({"name": "a", "interval": "hour", "format": "parquet", "bucket": "b",
        "ends_at": hour(11), "encryption": "AES256",
        "filters": [{"key": "$browser", "type": "event", "operator": "exact", "value": ["Firefox"]}],
        "access_key_id": "k", "secret_access_key": "s"});
    let made = world.ok("POST", "batch_exports", new).await;
    let id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    let path = format!("batch_exports/{id}");
    let from = "UPDATE batch_exports SET exported_until = $2 WHERE id = $1";
    let from = sqlx::query(from).bind(id).bind(hour(10));
    from.execute(&world.context.postgres).await.unwrap();
    export::schedule(&world.context, hour(14)).await.unwrap();
    let runs = async |query: &str| {
        let page = world
            .ok("GET", &format!("{path}/runs?{query}"), Value::Null)
            .await;
        page["results"].as_array().unwrap().clone()
    };
    assert_eq!(runs("").await.len(), 1, "nothing after its end");

    let past = json!({"from": hour(5), "to": hour(8)});
    let started = world.ok("POST", &format!("{path}/runs"), past).await;
    assert_eq!(started["runs"], 3);
    let backfills = async || {
        world
            .ok("GET", &format!("{path}/backfills"), Value::Null)
            .await
    };
    let one = backfills().await[0].clone();
    assert_eq!(
        (&one["status"], &one["runs"], &one["finished"]),
        (&json!("running"), &json!(3), &json!(0))
    );
    let own = runs(&format!("backfill={}", started["id"])).await;
    assert_eq!(own.len(), 3);
    let run = format!("{path}/runs/{}", own[0]["id"]);
    // Through a project of their own.
    for foreign in [
        format!("{run}/cancel"),
        format!("{run}/retry"),
        format!("{path}/runs"),
    ] {
        let answer = Request::builder()
            .method("POST")
            .uri(format!("/api/projects/1/{foreign}"))
            .header("authorization", "Test 1")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({"from": hour(5), "to": hour(8)}).to_string(),
            ))
            .unwrap();
        let answer = world.router.clone().oneshot(answer).await.unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{foreign}");
    }
    let cancelled = world.ok("POST", &format!("{run}/cancel"), json!({})).await;
    assert_eq!(cancelled["status"], "cancelled");
    let who = format!("Test {}", world.team.id);
    let cancel = format!("{run}/cancel");
    let again = world.call(&who, "POST", &cancel, json!({})).await;
    assert_eq!(again.0, StatusCode::CONFLICT);
    // A job that is still in the queue does nothing.
    let stop = CancellationToken::new();
    let job = export::Run.run(&world.context, json!({"run": own[0]["id"]}), stop);
    job.await.unwrap();
    assert_eq!(runs("status=cancelled").await.len(), 1);
    let stop = format!("{path}/backfills/{}/cancel", started["id"]);
    world.ok("POST", &stop, json!({})).await;
    assert_eq!(backfills().await[0]["status"], "cancelled");
    assert_eq!(runs("status=waiting").await.len(), 1);
    let retried = world.ok("POST", &format!("{run}/retry"), json!({})).await;
    assert_eq!(retried["status"], "waiting");
    let metrics = format!("{path}/metrics?interval=hour");
    let points = world.ok("GET", &metrics, Value::Null).await;
    assert_eq!(points[0]["cancelled"], 2);

    for (change, attr) in [
        (json!({"timezone": "Mars"}), "timezone"),
        (json!({"start_hour": 24}), "start_hour"),
        (json!({"compression": "rar"}), "compression"),
        (json!({"encryption": "aws:kms"}), "kms_key_id"),
        (
            json!({"filters": [{"type": "nonsense", "key": "a"}]}),
            "filters",
        ),
    ] {
        let (status, body) = world.call(&who, "PATCH", &path, change).await;
        assert_eq!(
            (status, &body["attr"]),
            (StatusCode::BAD_REQUEST, &json!(attr)),
            "{body}"
        );
    }
    world.call(&who, "DELETE", &path, json!({})).await;
    // What comes up while it is deleted waits, or it could never be done after that.
    let stop = CancellationToken::new();
    let job = export::Run.run(&world.context, json!({"run": own[0]["id"]}), stop);
    job.await.unwrap();
    let back = world
        .ok("POST", &format!("{path}/restore"), json!({}))
        .await;
    assert_eq!(runs("status=running").await.len(), 0);
    assert_eq!(
        (&back["enabled"], &back["needs_key"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(back["ends_at"], json!(hour(11)));
}

#[tokio::test]
async fn filters_choose_what_is_in_a_file() {
    let world = World::new().await;
    let server = MockServer::start().await;
    mock_s3(&server).await;
    world.send_with(&["paid"], true, r#"{"plan":"pro"}"#).await;
    world.send_with(&["paid"], true, r#"{"plan":"free"}"#).await;
    let new = json!({"name": "a", "interval": "hour", "format": "jsonl", "compression": "none",
        "bucket": "files", "endpoint": server.uri(), "access_key_id": "k",
        "secret_access_key": "s",
        "filters": [{"key": "plan", "type": "event", "operator": "exact", "value": ["pro"]}]});
    let made = world.ok("POST", "batch_exports", new).await;
    let export = row(&world, made["id"].as_str().unwrap().parse().unwrap()).await;
    let (now, day) = (Utc::now(), chrono::Duration::days(1));
    let stop = CancellationToken::new();
    let (span, names) = ((now - day, now + day), &mut vec![]);
    let written = export::write(&world.context, &export, span, 10, &stop, names).await;
    assert_eq!(written.unwrap().rows, 1);
    let requests = server.received_requests().await.unwrap();
    let file = requests
        .iter()
        .rfind(|it| it.method.as_str() == "PUT")
        .unwrap();
    let text = String::from_utf8(file.body.clone()).unwrap();
    assert!(text.contains("pro") && !text.contains("free"), "{text}");
}

#[tokio::test]
async fn once_for_each_person_in_an_hour() {
    let world = World::new().await;
    let server = MockServer::start().await;
    let mut hook = webhook(&server);
    hook["masking"] = json!({"by": "person", "seconds": 3600});
    let made = world.ok("POST", "destinations", hook).await;
    assert_eq!(made["masking"]["by"], "person");
    let (id, all) = (made["id"].clone(), webhook(&server));
    let all = world.ok("POST", "destinations", all).await["id"].clone();
    let mut reader = Reader::new(world.context.clone());
    world.send(&["paid", "paid"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    world.send(&["paid"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    assert_eq!(world.statuses(&id).await.len(), 1);
    assert_eq!(world.statuses(&all).await.len(), 3);
    // Its time is over.
    let over = "UPDATE destination_masks SET until = now() - interval '1 second'";
    sqlx::query(over)
        .execute(&world.context.postgres)
        .await
        .unwrap();
    world.send(&["paid"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    assert_eq!(world.statuses(&id).await.len(), 2);

    let path = format!("destinations/{}", id.as_str().unwrap());
    let renamed = world.ok("PATCH", &path, json!({"name": "b"})).await;
    assert_eq!(renamed["masking"]["seconds"], 3600, "stays");
    let without = world.ok("PATCH", &path, json!({"masking": null})).await;
    assert_eq!(without["masking"], Value::Null);
}

#[tokio::test]
async fn again_after_so_many_events() {
    let world = World::new().await;
    let server = MockServer::start().await;
    let mut hook = webhook(&server);
    hook["masking"] = json!({"by": "all", "seconds": 3600, "events": 3});
    let made = world.ok("POST", "destinations", hook).await;
    assert_eq!(made["masking"]["events"], 3);
    let mut reader = Reader::new(world.context.clone());
    // The 1st, the 4th and the 7th, however they are put together.
    for (names, sent) in [
        (&["paid"][..], 1),
        (&["paid"], 1),
        (&["paid", "paid"], 2),
        (&["paid", "paid", "paid"], 3),
        (&["other"], 3),
    ] {
        world.send(names, true).await;
        world.ingested().await;
        reader.step(false).await.unwrap();
        assert_eq!(world.statuses(&made["id"]).await.len(), sent);
    }
    // It counts again from the last one that was sent.
    let left: i64 = sqlx::query_scalar(
        "SELECT seen FROM destination_masks WHERE destination_id = $1::text::uuid",
    )
    .bind(made["id"].as_str().unwrap())
    .fetch_one(&world.context.postgres)
    .await
    .unwrap();
    assert_eq!(left, 1);
}

#[tokio::test]
async fn some_events_have_another_content() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let mut hook = webhook(&server);
    hook["filters"] = json!({"events": [{"id": "paid"}, {"id": "left"}, {"id": "came"}]});
    hook["mappings"] = json!([
        {"filters": {"events": [{"id": "paid", "properties": [
            {"key": "plan", "type": "event", "operator": "exact", "value": ["pro"]}]}]},
            "inputs": {"body": {"money": "{event.properties.plan}"}, "unknown": 1}},
        {"filters": {"events": [{"id": "paid"}, {"id": "left"}]},
            "inputs": {"body": {"other": "{event.event}"}}},
    ]);
    let made = world.ok("POST", "destinations", hook.clone()).await;
    let inputs = &made["mappings"][0]["inputs"];
    assert_eq!(
        inputs,
        &json!({"body": {"money": "{event.properties.plan}"}})
    );
    let mut reader = Reader::new(world.context.clone());
    world.send_with(&["paid"], true, r#"{"plan":"pro"}"#).await;
    world.send(&["paid", "left", "came"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    world.deliver(&made["id"]).await;
    let requests = server.received_requests().await.unwrap();
    // The rest of the inputs is the same for all.
    assert!(requests.iter().all(|it| it.headers["x-key"] == "s3cret"));
    let mut bodies: Vec<String> = requests
        .iter()
        .map(|it| String::from_utf8(it.body.clone()).unwrap())
        .collect();
    bodies.sort();
    let expected = [
        json!({"money": "pro"}),
        json!({"other": "left"}),
        json!({"other": "paid"}),
        json!({"what": "came", "who": "Ann"}),
    ];
    let bodies: Vec<Value> = bodies
        .iter()
        .map(|it| serde_json::from_str(it).unwrap())
        .collect();
    assert_eq!(bodies, expected);

    // A test shows the content of the event that is given.
    let mut ask = hook.clone();
    ask["pretend"] = json!(true);
    ask["event"] = json!({"event": "left"});
    let shown = world.ok("POST", "destinations/test", ask).await;
    let body: Value = serde_json::from_str(shown["request"]["body"].as_str().unwrap()).unwrap();
    assert_eq!(body, json!({"other": "left"}));

    let path = format!("destinations/{}", made["id"].as_str().unwrap());
    let renamed = world.ok("PATCH", &path, json!({"name": "b"})).await;
    assert_eq!(renamed["mappings"], made["mappings"], "stays");
    let copy = format!("{path}/duplicate");
    let copy = world.ok("POST", &copy, Value::Null).await;
    assert_eq!(copy["mappings"], made["mappings"]);
    let who = format!("Test {}", world.team.id);
    for (mapping, attr) in [
        (
            json!({"inputs": {"url": "https://other.example"}}),
            "mappings.0.inputs.url",
        ),
        (
            json!({"inputs": {"secret_headers": {"a": "b"}}}),
            "mappings.0.inputs.secret_headers",
        ),
        (
            json!({"inputs": {"body": "{event."}}),
            "mappings.0.inputs.body",
        ),
        (
            json!({"inputs": {}, "filters": {"events": "x"}}),
            "mappings.0.filters",
        ),
    ] {
        let change = json!({"mappings": [mapping]});
        let (status, body) = world.call(&who, "PATCH", &path, change).await;
        assert_eq!((status.as_u16(), &body["attr"]), (400, &json!(attr)));
    }
    let many = json!({"mappings": vec![json!({"inputs": {}}); 21]});
    assert_eq!(world.call(&who, "PATCH", &path, many).await.0, 400);
    // One that cannot be read stops everything, and nothing goes out with another content.
    let before = server.received_requests().await.unwrap().len();
    sqlx::query("UPDATE destinations SET mappings = '[{\"text\": 1}]' WHERE id = $1::text::uuid")
        .bind(made["id"].as_str().unwrap())
        .execute(&world.context.postgres)
        .await
        .unwrap();
    world.send(&["left"], true).await;
    world.ingested().await;
    reader.step(false).await.unwrap();
    world.deliver(&made["id"]).await;
    let after = server.received_requests().await.unwrap().len();
    assert_eq!(after, before);
    let off = world.ok("GET", &path, Value::Null).await;
    assert_eq!(off["enabled"], false);
    let why = off["disabled_reason"].as_str().unwrap();
    assert!(why.contains("cannot be read"), "{why}");
    assert!(
        world
            .statuses(&made["id"])
            .await
            .contains(&"pending".into())
    );
    let without = world.ok("PATCH", &path, json!({"mappings": []})).await;
    assert_eq!(without["mappings"], json!([]));
}

#[tokio::test]
async fn a_test_takes_the_event_that_is_given() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    world.send(&["paid"], true).await;
    let filters = webhook(&server)["filters"].clone();
    let ask = json!({"filters": filters});
    let sample = world.ok("POST", "destinations/sample", ask).await;
    assert_eq!(sample["is_example"], false);
    assert_eq!(sample["event"]["person"]["properties"]["name"], "Ann");
    let ask = json!({"filters": filters, "skip": 9});
    let other = world.ok("POST", "destinations/sample", ask).await;
    assert_eq!(other["is_example"], true, "there is only one");

    let mut test = json!({"template_id": "webhook", "inputs": webhook(&server)["inputs"],
        "filters": filters, "event": sample["event"], "pretend": true});
    test["event"]["person"]["properties"]["name"] = "Bob".into();
    let result = world.ok("POST", "destinations/test", test.clone()).await;
    assert_eq!(
        (&result["ok"], &result["is_pretended"]),
        (&json!(true), &json!(true))
    );
    let body = result["request"]["body"].as_str().unwrap();
    assert!(body.contains("Bob"), "{body}");
    assert!(!result.to_string().contains("s3cret"), "{result}");
    assert!(server.received_requests().await.unwrap().is_empty());
    test["pretend"] = false.into();
    let result = world.ok("POST", "destinations/test", test.clone()).await;
    assert_eq!(
        (&result["ok"], &result["status_code"]),
        (&json!(true), &json!(200))
    );
    test["event"]["event"] = "other".into();
    let result = world.ok("POST", "destinations/test", test).await;
    assert_eq!(
        (&result["ok"], &result["is_skipped"]),
        (&json!(false), &json!(true))
    );
}

#[tokio::test]
async fn deliveries_can_be_found_counted_and_sent_again() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let id = world.ok("POST", "destinations", webhook(&server)).await["id"].clone();
    let uuids = world.send(&["paid", "paid"], true).await;
    send_all(&world, &[&id]).await;
    let path = format!("destinations/{}", id.as_str().unwrap());
    let count = async |query: &str| {
        let page = format!("{path}/deliveries?count=true&{query}");
        world.ok("GET", &page, Value::Null).await["count"].clone()
    };
    assert_eq!(
        count("status=sent,failed&date_from=-1h&person=ann").await,
        2
    );
    assert_eq!(count(&format!("search={}", uuids[0])).await, 1);
    assert_eq!(count("search=PAI").await, 2);
    assert_eq!(count("person=bob").await, 0);
    assert_eq!(count("date_to=2020-01-01").await, 0);
    let sum = async || {
        let points = world
            .ok("GET", &format!("{path}/metrics"), Value::Null)
            .await;
        let points = points.as_array().unwrap().clone();
        points
            .iter()
            .map(|point| point["sent"].as_i64().unwrap())
            .sum::<i64>()
    };
    assert_eq!(sum().await, 2);
    let list = world.ok("GET", "destinations", Value::Null).await;
    let week = list[0]["last_week"].as_array().unwrap();
    assert_eq!((week.len(), &week[6]["sent"]), (7, &json!(2)));

    let retry = json!({"filter": {"status": "sent", "date_from": "-1h"}});
    let retried = world
        .ok("POST", &format!("{path}/deliveries/retry"), retry)
        .await;
    assert_eq!(retried["count"], 2);
    world.deliver(&id).await;
    // Old ones go, and their numbers stay.
    let old = "UPDATE destination_deliveries SET created_at = now() - interval '8 days'
        WHERE event_uuid = $1";
    let old = sqlx::query(old).bind(uuids[0]);
    old.execute(&world.context.postgres).await.unwrap();
    for _ in 0..2 {
        let clean = crate::deliver::CleanUp;
        let clean = clean.run(&world.context, Value::Null, CancellationToken::new());
        clean.await.unwrap();
    }
    assert_eq!(world.statuses(&id).await.len(), 1);
    let points = format!("{path}/metrics?date_from=-30d&interval=week");
    let points = world.ok("GET", &points, Value::Null).await;
    let points = points.as_array().unwrap().iter();
    let sent: i64 = points.map(|point| point["sent"].as_i64().unwrap()).sum();
    assert_eq!(sent, 2);
}

#[tokio::test]
async fn a_deleted_one_can_come_back_for_an_hour() {
    let world = World::new().await;
    let server = MockServer::start().await;
    let made = world.ok("POST", "destinations", webhook(&server)).await;
    let id: Uuid = made["id"].as_str().unwrap().parse().unwrap();
    let path = format!("destinations/{id}");
    let copy = world
        .ok("POST", &format!("{path}/duplicate"), json!({}))
        .await;
    assert_eq!(
        (&copy["name"], &copy["enabled"]),
        (&json!("Hook (copy)"), &json!(false))
    );
    let copy: Uuid = copy["id"].as_str().unwrap().parse().unwrap();
    let secrets = async |id: Uuid| {
        let sql = format!(
            "SELECT {} FROM destinations WHERE id = $1",
            crate::store::COLUMNS
        );
        let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id);
        let row: crate::store::Destination = row.fetch_one(&world.context.postgres).await.unwrap();
        row.secrets(&world.context.secrets).unwrap()
    };
    assert_eq!(secrets(copy).await["secret_headers"]["X-Key"], "s3cret");

    let who = format!("Test {}", world.team.id);
    let restore = format!("{path}/restore");
    let early = world.call(&who, "POST", &restore, json!({})).await;
    assert_eq!(early.0, StatusCode::NOT_FOUND, "it is there");
    world.call(&who, "DELETE", &path, json!({})).await;
    let back = world.ok("POST", &restore, json!({})).await;
    assert_eq!(
        (&back["enabled"], &back["name"]),
        (&json!(true), &json!("Hook"))
    );
    assert_eq!(secrets(id).await["secret_headers"]["X-Key"], "s3cret");
    world.call(&who, "DELETE", &path, json!({})).await;
    let long = "UPDATE destinations SET deleted_at = now() - interval '2 hours' WHERE id = $1";
    let long = sqlx::query(long).bind(id);
    long.execute(&world.context.postgres).await.unwrap();
    let late = world.call(&who, "POST", &restore, json!({})).await;
    assert_eq!(late.0, StatusCode::NOT_FOUND);
    let clean = crate::deliver::CleanUp;
    let clean = clean.run(&world.context, Value::Null, CancellationToken::new());
    clean.await.unwrap();
    assert!(secrets(id).await.is_empty(), "secrets are not kept");
}

#[tokio::test]
async fn nothing_is_restored_beyond_the_limit() {
    let world = World::new().await;
    let who = format!("Test {}", world.team.id);
    // As many as a project can have, and one more that was deleted.
    let destinations = "INSERT INTO destinations (team_id, name, template_id, enabled, deleted_at)
         SELECT $1, 'Hook', 'webhook', false, CASE WHEN number = 0 THEN now() END
         FROM generate_series(0, 200) number";
    let exports = "INSERT INTO batch_exports (team_id, name, interval, format, bucket, region,
             credentials, enabled, exported_until, deleted_at)
         SELECT $1, 'Lake', 'day', 'parquet', 'lake', 'eu-central-1', '', false, now(),
             CASE WHEN number = 0 THEN now() END
         FROM generate_series(0, 50) number";
    let first = "DELETE FROM destinations WHERE id = (SELECT id FROM destinations
         WHERE team_id = $1 AND deleted_at IS NULL LIMIT 1)";
    let first_export = "DELETE FROM batch_exports WHERE id = (SELECT id FROM batch_exports
         WHERE team_id = $1 AND deleted_at IS NULL LIMIT 1)";
    let gone = "SELECT id FROM destinations WHERE team_id = $1 AND deleted_at IS NOT NULL";
    let gone_export = "SELECT id FROM batch_exports WHERE team_id = $1 AND deleted_at IS NOT NULL";
    for (kind, fill, gone, less) in [
        ("destinations", destinations, gone, first),
        ("batch_exports", exports, gone_export, first_export),
    ] {
        let postgres = &world.context.postgres;
        let filled = sqlx::query(fill).bind(world.team.id).execute(postgres);
        filled.await.unwrap();
        let id: Uuid = sqlx::query_scalar(gone)
            .bind(world.team.id)
            .fetch_one(postgres)
            .await
            .unwrap();
        let path = format!("{kind}/{id}/restore");
        let full = world.call(&who, "POST", &path, json!({})).await;
        assert_eq!(full.0, StatusCode::BAD_REQUEST, "{kind} {}", full.1);
        let removed = sqlx::query(less).bind(world.team.id).execute(postgres);
        removed.await.unwrap();
        world.ok("POST", &path, json!({})).await;
    }
}

async fn row(world: &World, id: Uuid) -> export::Export {
    let sql = format!(
        "SELECT {} FROM batch_exports WHERE id = $1",
        export::COLUMNS
    );
    let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(id);
    row.fetch_one(&world.context.postgres).await.unwrap()
}

#[tokio::test]
async fn one_from_posthog_starts_only_when_it_is_complete() {
    let world = World::new().await;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO destinations (team_id, name, template_id, inputs, enabled, moved_note) \
         VALUES ($1, 'Chat', 'slack', '{\"text\": \"{event.event}\"}', false, \
             'It posted to #general.') RETURNING id",
    )
    .bind(world.team.id)
    .fetch_one(&world.context.postgres)
    .await
    .unwrap();
    let path = format!("destinations/{id}");
    let shown = world.ok("GET", &path, Value::Null).await;
    assert_eq!(shown["moved_note"], "It posted to #general.");
    let who = format!("Test {}", world.team.id);
    let on = json!({"enabled": true});
    let (status, body) = world.call(&who, "PATCH", &path, on.clone()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body.to_string().contains("url"), "{body}");
    let inputs = json!({"url": "https://hooks.example.com/a", "text": "{event.event}"});
    world.ok("PATCH", &path, json!({"inputs": inputs})).await;
    let shown = world.ok("PATCH", &path, on).await;
    assert_eq!(
        (&shown["enabled"], &shown["moved_note"]),
        (&json!(true), &Value::Null)
    );
}

#[tokio::test]
async fn an_export_from_posthog_says_what_to_check_and_needs_its_key() {
    let world = World::new().await;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO batch_exports (team_id, name, interval, format, bucket, region, credentials, \
             enabled, exported_until, moved_note) \
         VALUES ($1, 'Lake', 'day', 'parquet', 'lake', 'eu-central-1', '', false, now(), \
             'Check the folder.') RETURNING id",
    )
    .bind(world.team.id)
    .fetch_one(&world.context.postgres)
    .await
    .unwrap();
    let path = format!("batch_exports/{id}");
    let shown = world.ok("GET", &path, Value::Null).await;
    assert_eq!(shown["moved_note"], "Check the folder.");
    assert_eq!(shown["needs_key"], true);
    let who = format!("Test {}", world.team.id);
    let (status, _) = world
        .call(&who, "PATCH", &path, json!({"enabled": true}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let key = json!({"enabled": true, "access_key_id": "a", "secret_access_key": "b"});
    let shown = world.ok("PATCH", &path, key).await;
    assert_eq!(
        (&shown["enabled"], &shown["moved_note"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(shown["needs_key"], false);
}
