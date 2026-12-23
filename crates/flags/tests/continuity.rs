//! Experience continuity and the state of the database.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::persons::MAX_ID_CHARS;
use app_core::teams::Team;
use app_core::testing;
use app_flags::evaluate::{self, Selection, Subject};
use app_flags::model::Definitions;
use app_flags::store::{self, Deadline};
use app_flags::turns;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tower::ServiceExt;

struct Project {
    context: Context,
    router: Router,
    team: Team,
}

async fn flag(context: &Context, team: &Team, key: &str, filters: Value) {
    sqlx::query(
        "INSERT INTO feature_flags (team_id, key, filters, ensure_experience_continuity) \
         VALUES ($1, $2, $3, true)",
    )
    .bind(team.id)
    .bind(key)
    .bind(filters)
    .execute(&context.postgres)
    .await
    .unwrap();
}

fn half() -> Value {
    json!({"groups": [{"properties": [], "rollout_percentage": 50}]})
}

impl Project {
    /// With two flags that need the stored id.
    async fn start() -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let context = testing::context_with(vec![team.clone()]);
        flag(&context, &team, "one", half()).await;
        flag(&context, &team, "two", half()).await;
        let router = app_flags::routes()
            .split_for_parts()
            .0
            .with_state(context.clone());
        Self {
            context,
            router,
            team,
        }
    }

    async fn person(&self, distinct_ids: &[&str]) -> i64 {
        sqlx::query_scalar(
            "WITH p AS (INSERT INTO persons (team_id, uuid, created_at) \
               VALUES ($1, gen_random_uuid(), now()) RETURNING id), \
             d AS (INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
               SELECT $1, d, p.id FROM p, unnest($2::text[]) d) SELECT id FROM p",
        )
        .bind(self.team.id)
        .bind(distinct_ids)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn overrides(&self, person: i64) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT flag_key, hash_key FROM flag_hash_key_overrides \
             WHERE team_id = $1 AND person_id = $2 ORDER BY flag_key",
        )
        .bind(self.team.id)
        .bind(person)
        .fetch_all(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn ask(&self, distinct_id: &str, anonymous_id: Option<&str>) -> Value {
        let mut body = json!({"token": self.team.api_token, "distinct_id": distinct_id});
        if let Some(id) = anonymous_id {
            body["$anon_distinct_id"] = id.into();
        }
        let request = Request::post("/flags/?v=2").header("content-type", "application/json");
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }
}

fn is_on(answer: &Value, key: &str) -> bool {
    assert_eq!(answer["errorsWhileComputingFlags"], false, "{answer}");
    answer["flags"][key]["enabled"].as_bool().unwrap()
}

fn expected(key: &str, id: &str) -> bool {
    evaluate::hash(&format!("{key}."), id, "") <= 0.5
}

/// An id that gets another result than `other`.
fn unlike(key: &str, other: &str) -> String {
    let mut ids = (0..).map(|number| format!("anon-{number}"));
    ids.find(|id| expected(key, id) != expected(key, other))
        .unwrap()
}

#[tokio::test]
async fn keeps_the_result_after_login() {
    let project = Project::start().await;
    let anonymous = unlike("one", "user");
    let person = project.person(&["user", &anonymous]).await;
    assert_eq!(
        is_on(&project.ask("user", None).await, "one"),
        expected("one", "user")
    );
    let answer = project.ask("user", Some(&anonymous)).await;
    for key in ["one", "two"] {
        assert_eq!(is_on(&answer, key), expected(key, &anonymous));
    }
    let kept = vec![
        ("one".into(), anonymous.clone()),
        ("two".into(), anonymous.clone()),
    ];
    assert_eq!(project.overrides(person).await, kept);
    // It stays, also without the earlier id and with a third one.
    assert_eq!(project.ask("user", None).await["flags"], answer["flags"]);
    assert_eq!(
        project.ask("user", Some("later")).await["flags"],
        answer["flags"]
    );
    assert_eq!(project.overrides(person).await, kept);
}

#[tokio::test]
async fn unknown_people_are_not_stored() {
    let project = Project::start().await;
    let anonymous = unlike("one", "user");
    // As long as there is no person, the id in the request decides.
    let answer = project.ask("user", Some(&anonymous)).await;
    println!("{}", answer["flags"]["one"]);
    assert_eq!(answer["errorsWhileComputingFlags"], false);
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM flag_hash_key_overrides WHERE team_id = $1")
            .bind(project.team.id)
            .fetch_one(&project.context.postgres)
            .await
            .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn parallel_requests_agree() {
    let project = Project::start().await;
    for round in 0..10 {
        let ids: Vec<String> = (0..8).map(|number| format!("a{round}-{number}")).collect();
        let user = format!("user{round}");
        let person = project.person(&[&user]).await;
        let requests = ids.iter().map(|id| project.ask(&user, Some(id)));
        let answers = futures::future::join_all(requests).await;
        let kept = project.overrides(person).await;
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].1, kept[1].1, "one request stored both");
        for answer in answers {
            for (key, id) in &kept {
                assert_eq!(
                    is_on(&answer, key),
                    expected(key, id),
                    "all give the stored one"
                );
            }
        }
    }
}

/// While requests come in, their persons are merged and deleted.
#[tokio::test]
async fn merges_at_the_same_time() {
    let project = Project::start().await;
    let postgres = &project.context.postgres;
    let team = project.team.id;
    for round in 0..20 {
        let (user, anonymous) = (format!("u{round}"), format!("a{round}"));
        let kept = project.person(&[&user]).await;
        let gone = project.person(&[&anonymous]).await;
        let merge = async {
            let mut transaction = postgres.begin().await.unwrap();
            for statement in [
                "UPDATE person_distinct_ids SET person_id = $2 WHERE team_id = $1 AND person_id = $3",
                "INSERT INTO flag_hash_key_overrides SELECT team_id, $2, flag_key, hash_key \
                 FROM flag_hash_key_overrides WHERE team_id = $1 AND person_id = $3 \
                 ON CONFLICT DO NOTHING",
                "DELETE FROM flag_hash_key_overrides WHERE team_id = $1 AND person_id = $3 AND $2 > 0",
                "DELETE FROM persons WHERE team_id = $1 AND id = $3 AND $2 > 0",
            ] {
                sqlx::query(statement)
                    .bind(team)
                    .bind(kept)
                    .bind(gone)
                    .execute(&mut *transaction)
                    .await?;
            }
            transaction.commit().await
        };
        let requests = (0..4).map(|_| project.ask(&user, Some(&anonymous)));
        let (answers, merged) = tokio::join!(futures::future::join_all(requests), merge);
        for answer in answers {
            assert_eq!(is_on(&answer, "one"), expected("one", &anonymous));
        }
        // A merge that met new rows is tried again by its owner.
        if let Err(error) = merged {
            let code = error.as_database_error().and_then(|error| error.code());
            assert!(
                matches!(code.as_deref(), Some("23503" | "40P01")),
                "{error}"
            );
        }
        let after = project.ask(&user, None).await;
        assert_eq!(is_on(&after, "one"), expected("one", &anonymous));
    }
}

#[tokio::test]
async fn a_broken_database_gives_no_wrong_value() {
    let project = Project::start().await;
    flag(
        &project.context,
        &project.team,
        "plain",
        json!({"groups": [{"properties": []}]}),
    )
    .await;
    let off = "UPDATE feature_flags SET ensure_experience_continuity = false \
               WHERE team_id = $1 AND key = 'plain'";
    sqlx::query(off)
        .bind(project.team.id)
        .execute(&project.context.postgres)
        .await
        .unwrap();
    let by_plan = json!({"groups": [{"properties": [
        {"key": "plan", "type": "person", "value": "pro", "operator": "is_not"}]}]});
    flag(&project.context, &project.team, "by-plan", by_plan).await;
    let definitions = store::store()
        .definitions(&project.context, &project.team, Deadline::default())
        .await
        .unwrap();

    let closed = testing::context().postgres;
    closed.close().await;
    let mut subject = Subject {
        distinct_id: "user".into(),
        ..Subject::default()
    };
    subject.complete();
    let selection = Selection::default();
    let needs = evaluate::needs(&definitions, &selection, &subject);
    let (team, deadline) = (project.team.id, Deadline::default());
    let stored = store::read_stored(&closed, team, &definitions, &subject, &needs, deadline).await;
    assert!(stored.properties_failed && stored.ids_failed);
    let settings = app_flags::matching::Settings {
        timezone: chrono_tz::UTC,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    };
    let result = evaluate::evaluate(
        &definitions,
        &selection,
        &subject,
        &needs,
        &stored,
        settings,
    );
    assert!(result.errors);
    let outcomes: HashMap<_, _> = result
        .flags
        .iter()
        .map(|(index, outcome)| (definitions.flags[*index].key.as_str(), outcome))
        .collect();
    assert!(outcomes["plain"].enabled && !outcomes["plain"].failed);
    assert_eq!(
        (outcomes["by-plan"].failed, outcomes["by-plan"].code),
        (true, "database_error")
    );
    assert_eq!(
        (outcomes["one"].failed, outcomes["one"].code),
        (true, "hash_key_override_error")
    );

    // Without any known definitions the answer is an error, not an empty list.
    let team = Team {
        id: app_core::ids::TeamId(-1),
        ..project.team.clone()
    };
    let context = Context {
        postgres: closed,
        ..testing::context_with(vec![team.clone()])
    };
    let router = app_flags::routes().split_for_parts().0.with_state(context);
    let body = json!({"token": team.api_token, "distinct_id": "x"}).to_string();
    let request = Request::post("/flags/?v=2").body(Body::from(body)).unwrap();
    assert_eq!(router.oneshot(request).await.unwrap().status(), 503);
}

/// Between the server and its database. It can hold back answers, and counts statements.
struct Gate {
    context: Context,
    open: Arc<watch::Sender<bool>>,
    /// Closes with the next statement, which reaches the database.
    close_on_statement: Arc<AtomicBool>,
    statements: Arc<AtomicUsize>,
}

impl Gate {
    async fn new(project: &Project) -> Self {
        let options = project.context.postgres.connect_options();
        let target = (options.get_host().to_owned(), options.get_port());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (open, is_open) = watch::channel(true);
        let open = Arc::new(open);
        let close_on_statement = Arc::new(AtomicBool::new(false));
        let close = (Arc::clone(&open), Arc::clone(&close_on_statement));
        let statements = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&statements);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(target.clone()).await.unwrap();
                let (mut from_client, mut to_client) = client.into_split();
                let (mut from_server, mut to_server) = server.into_split();
                let (mut is_open, counter) = (is_open.clone(), Arc::clone(&counter));
                let (open, close_on_statement) = close.clone();
                tokio::spawn(async move {
                    let (mut buffer, mut pending) = (vec![0; 64 * 1024], Vec::new());
                    let mut started = false;
                    while let Ok(read @ 1..) = from_client.read(&mut buffer).await {
                        pending.extend_from_slice(&buffer[..read]);
                        let before = counter.load(Ordering::SeqCst);
                        count(&mut pending, &mut started, &counter);
                        if counter.load(Ordering::SeqCst) > before
                            && close_on_statement.swap(false, Ordering::SeqCst)
                        {
                            open.send_replace(false);
                        }
                        if to_server.write_all(&buffer[..read]).await.is_err() {
                            break;
                        }
                    }
                });
                tokio::spawn(async move {
                    let mut buffer = vec![0; 64 * 1024];
                    while let Ok(read @ 1..) = from_server.read(&mut buffer).await {
                        if is_open.wait_for(|open| *open).await.is_err()
                            || to_client.write_all(&buffer[..read]).await.is_err()
                        {
                            break;
                        }
                    }
                });
            }
        });
        let options = options.as_ref().clone().host("127.0.0.1").port(port);
        Self {
            context: Context {
                postgres: sqlx::PgPool::connect_lazy_with(options),
                ..project.context.clone()
            },
            open,
            close_on_statement,
            statements,
        }
    }

    async fn definitions(&self, team: &Team) -> Arc<Definitions> {
        let deadline = Deadline::default();
        let definitions = store::store().definitions(&self.context, team, deadline);
        definitions.await.unwrap()
    }
}

/// Counts the `Execute` messages, and leaves an incomplete message in `pending`.
fn count(pending: &mut Vec<u8>, started: &mut bool, counter: &AtomicUsize) {
    loop {
        // The first messages have no type: a request for TLS, and the start.
        let head = usize::from(*started);
        let Some(length) = pending.get(head..head + 4) else {
            return;
        };
        let length = u32::from_be_bytes(length.try_into().unwrap()) as usize;
        if pending.len() < head + length {
            return;
        }
        let message: Vec<u8> = pending.drain(..head + length).collect();
        match *started {
            true if message[0] == b'E' => drop(counter.fetch_add(1, Ordering::SeqCst)),
            true => {}
            false => *started = length != 8,
        }
    }
}

/// Longer than definitions are used without a look at the database.
async fn grow_old() {
    tokio::time::sleep(Duration::from_millis(2100)).await;
}

fn keys(definitions: &Definitions) -> Vec<&str> {
    let keys = definitions.flags.iter().map(|flag| flag.key.as_str());
    let mut keys: Vec<_> = keys.collect();
    keys.sort_unstable();
    keys
}

/// SDKs give up after 3 seconds, and then have no flags at all.
#[tokio::test]
async fn a_slow_database_does_not_hold_up_the_answer() {
    let project = Project::start().await;
    let everybody = json!({"groups": [{}]});
    flag(&project.context, &project.team, "plain", everybody.clone()).await;
    sqlx::query("UPDATE feature_flags SET ensure_experience_continuity = false WHERE team_id = $1 AND key = 'plain'")
        .bind(project.team.id)
        .execute(&project.context.postgres)
        .await
        .unwrap();
    let gate = Gate::new(&project).await;
    let slow = Project {
        router: app_flags::routes()
            .split_for_parts()
            .0
            .with_state(gate.context.clone()),
        context: gate.context.clone(),
        team: project.team.clone(),
    };
    let known = gate.definitions(&project.team).await;
    gate.open.send_replace(false);
    grow_old().await;

    let start = Instant::now();
    let same = gate.definitions(&project.team).await;
    assert!(Arc::ptr_eq(&known, &same));
    assert!(
        start.elapsed() < Duration::from_millis(600),
        "{:?}",
        start.elapsed()
    );
    // The read goes on, and nobody waits for it again.
    let start = Instant::now();
    gate.definitions(&project.team).await;
    assert!(
        start.elapsed() < Duration::from_millis(100),
        "{:?}",
        start.elapsed()
    );

    // A flag that needs the database fails in time, and the others have their answer.
    let start = Instant::now();
    let answer = slow.ask("user", Some("earlier")).await;
    assert!(
        start.elapsed() < Duration::from_millis(2500),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(answer["errorsWhileComputingFlags"], true);
    assert_eq!(answer["flags"]["plain"]["enabled"], true);
    assert_eq!(answer["flags"]["one"]["failed"], true);

    // Without known flags there is an error, also in time.
    let other = testing::new_team(&project.context).await;
    let start = Instant::now();
    let nothing = store::store().definitions(&gate.context, &other, Deadline::default());
    assert!(nothing.await.is_err());
    assert!(
        start.elapsed() < Duration::from_millis(2500),
        "{:?}",
        start.elapsed()
    );

    flag(&project.context, &project.team, "new", everybody).await;
    gate.open.send_replace(true);
    grow_old().await;
    let now = gate.definitions(&project.team).await;
    assert_eq!(keys(&now), ["new", "one", "plain", "two"]);
}

#[tokio::test]
async fn known_flags_are_kept() {
    let project = Project::start().await;
    let load = async |context: &Context| {
        let deadline = Deadline::default();
        let definitions = store::store().definitions(context, &project.team, deadline);
        definitions.await.unwrap()
    };
    let known = load(&project.context).await;
    grow_old().await;
    let same = load(&project.context).await;
    assert!(
        Arc::ptr_eq(&known, &same),
        "nothing changed, so nothing is read again"
    );

    let broken = testing::context_with(vec![project.team.clone()]);
    broken.postgres.close().await;
    grow_old().await;
    assert!(
        Arc::ptr_eq(&known, &load(&broken).await),
        "better than an error"
    );

    flag(&project.context, &project.team, "new", half()).await;
    grow_old().await;
    assert_eq!(keys(&*load(&project.context).await), ["new", "one", "two"]);
}

/// The answer to a read that started before a change arrives after it.
#[tokio::test]
async fn a_change_during_a_read_is_seen() {
    let project = Project::start().await;
    let gate = Arc::new(Gate::new(&project).await);
    sqlx::query("SELECT 1")
        .execute(&gate.context.postgres)
        .await
        .unwrap();
    gate.close_on_statement.store(true, Ordering::SeqCst);
    let (early, team) = (Arc::clone(&gate), project.team.clone());
    let early = tokio::spawn(async move { keys(&*early.definitions(&team).await).len() });
    tokio::time::sleep(Duration::from_millis(300)).await;

    flag(&project.context, &project.team, "new", half()).await;
    store::store().changed(project.team.id);
    let (late, team) = (Arc::clone(&gate), project.team.clone());
    let late = tokio::spawn(async move { keys(&*late.definitions(&team).await).len() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    gate.open.send_replace(true);
    early.await.unwrap();
    assert_eq!(late.await.unwrap(), 3);
    for _ in 0..5 {
        assert_eq!(gate.definitions(&project.team).await.flags.len(), 3);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Large patterns wait until others are done, but no request waits for that.
#[tokio::test]
async fn old_flags_are_served_while_large_patterns_wait_for_their_turn() {
    let (project, other) = (Project::start().await, Project::start().await);
    let load = async |project: &Project| {
        let start = Instant::now();
        let deadline = Deadline::default();
        let found = store::store().definitions(&project.context, &project.team, deadline);
        (keys(&found.await.unwrap()).len(), start.elapsed())
    };
    assert_eq!(load(&project).await.0, 2);
    let mut turns = vec![];
    for _ in 0..turns::BUILDS {
        turns.push(turns::build(true).await.unwrap());
    }
    // Look-behinds of varying length are cheap to compile for their size.
    let properties = ["a", "b", "c"].map(|end| {
        json!({"key": "a", "type": "person", "operator": "regex",
               "value": format!("(?<=x{{0,20000}}){end}")})
    });
    let large = json!({"groups": [{"properties": properties, "rollout_percentage": 100}]});
    flag(&project.context, &project.team, "large", large).await;
    store::store().changed(project.team.id);
    for _ in 0..3 {
        let (count, time) = load(&project).await;
        assert_eq!(count, 2, "there is no turn for the new one yet");
        assert!(time < Duration::from_millis(600), "{time:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // Others have no large patterns, and nothing in memory yet.
    assert_eq!(load(&other).await.0, 2);
    flag(&other.context, &other.team, "new", half()).await;
    store::store().changed(other.team.id);
    assert_eq!(load(&other).await.0, 3);

    turns.pop();
    let start = Instant::now();
    while load(&project).await.0 == 2 {
        assert!(start.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(load(&project).await.0, 3);
}

#[tokio::test]
async fn two_statements_for_the_first_request() {
    let project = Project::start().await;
    project.person(&["user"]).await;
    let gate = Gate::new(&project).await;
    sqlx::query("SELECT 1")
        .execute(&gate.context.postgres)
        .await
        .unwrap();
    let router = app_flags::routes().split_for_parts().0;
    let project = Project {
        router: router.with_state(gate.context.clone()),
        ..project
    };
    let run = async || {
        let before = gate.statements.load(Ordering::SeqCst);
        project.ask("user", None).await;
        gate.statements.load(Ordering::SeqCst) - before
    };
    assert_eq!(run().await, 2, "definitions, and the person");
    assert_eq!(run().await, 1);
    flag(&project.context, &project.team, "new", half()).await;
    store::store().changed(project.team.id);
    assert_eq!(run().await, 2, "after a change too");
}

/// PostHog keeps ids for enabled flags only.
#[tokio::test]
async fn disabled_flags_keep_no_ids() {
    let project = Project::start().await;
    sqlx::query("UPDATE feature_flags SET active = false WHERE team_id = $1 AND key = 'two'")
        .bind(project.team.id)
        .execute(&project.context.postgres)
        .await
        .unwrap();
    let person = project.person(&["user"]).await;
    project.ask("user", Some("earlier")).await;
    let stored = project.overrides(person).await;
    assert_eq!(stored, [("one".into(), "earlier".into())]);
}

async fn remember(project: &Project, person: i64, key: &str, id: &str) {
    sqlx::query("INSERT INTO flag_hash_key_overrides VALUES ($1, $2, $3, $4)")
        .bind(project.team.id)
        .bind(person)
        .bind(key)
        .bind(id)
        .execute(&project.context.postgres)
        .await
        .unwrap();
}

/// An id of this many characters, of which every one takes two bytes. Its first
/// [`MAX_ID_CHARS`] give another result for "one" than "user" and than all of it.
fn long(characters: usize) -> String {
    let ids = (0..).map(|number| {
        let start = format!("anon-{number}-");
        let rest = characters - start.len();
        start + &"é".repeat(rest)
    });
    let mut ids = ids.filter(|id| {
        let kept = expected("one", &cut(id));
        kept != expected("one", "user") && (kept != expected("one", id) || cut(id) == *id)
    });
    ids.next().unwrap()
}

fn cut(id: &str) -> String {
    id.chars().take(MAX_ID_CHARS).collect()
}

/// Strangers choose it, and it is stored once for each flag.
#[tokio::test]
async fn an_id_before_login_is_stored_up_to_the_limit() {
    let project = Project::start().await;
    for characters in [20, MAX_ID_CHARS, MAX_ID_CHARS + 1, 1_000_000] {
        let (user, id) = (format!("user-{characters}"), long(characters));
        let person = project.person(&[&user]).await;
        let answer = project.ask(&user, Some(&id)).await;
        let kept = cut(&id);
        assert_eq!(kept == id, characters <= MAX_ID_CHARS);
        let stored = project.overrides(person).await;
        let right = [("one".into(), kept.clone()), ("two".into(), kept.clone())];
        assert!(stored == right, "{characters}");
        for answer in [answer, project.ask(&user, None).await] {
            assert_eq!(is_on(&answer, "one"), expected("one", &kept));
            assert_eq!(is_on(&answer, "two"), expected("two", &kept));
        }
        // Without a person nothing is stored, and the result is the same.
        let answer = project.ask("nobody", Some(&id)).await;
        assert_eq!(is_on(&answer, "one"), expected("one", &kept));
    }
}

#[tokio::test]
async fn every_way_to_send_an_id_before_login_has_the_limit() {
    let project = Project::start().await;
    let id = long(5000);
    let paths = [
        "/flags/",
        "/flags/?v=1",
        "/flags/?v=2",
        "/decide/",
        "/decide/?v=1",
        "/decide/?v=2",
        "/decide/?v=3",
        "/decide/?v=4",
    ];
    for (number, path) in paths.into_iter().enumerate() {
        for in_properties in [false, true] {
            let user = format!("user-{number}-{in_properties}");
            let person = project.person(&[&user]).await;
            let mut body = json!({"token": project.team.api_token, "distinct_id": user});
            match in_properties {
                true => body["person_properties"] = json!({"$anon_distinct_id": id}),
                false => body["$anon_distinct_id"] = id.as_str().into(),
            }
            let request = Request::post(path).header("content-type", "application/json");
            let request = request.body(Body::from(body.to_string())).unwrap();
            let response = project.router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), 200, "{path}");
            let stored = project.overrides(person).await;
            let right = [("one".into(), cut(&id)), ("two".into(), cut(&id))];
            assert!(stored == right, "{path} {in_properties}");
        }
    }
}

/// Older versions stored ids of any length. They are not read whole.
#[tokio::test]
async fn a_stored_id_is_read_up_to_the_limit() {
    let project = Project::start().await;
    let person = project.person(&["user"]).await;
    let (id, fits) = (long(1_000_000), long(MAX_ID_CHARS));
    remember(&project, person, "one", &id).await;
    remember(&project, person, "two", &fits).await;

    let definitions = store::store()
        .definitions(&project.context, &project.team, Deadline::default())
        .await
        .unwrap();
    let mut subject = Subject {
        distinct_id: "user".into(),
        ..Subject::default()
    };
    subject.complete();
    let needs = evaluate::needs(&definitions, &Selection::default(), &subject);
    let (postgres, team) = (&project.context.postgres, project.team.id);
    let deadline = Deadline::default();
    let stored = store::read_stored(postgres, team, &definitions, &subject, &needs, deadline).await;
    assert!(!stored.ids_failed);
    assert!(stored.ids["one"] == cut(&id) && stored.ids["two"] == fits);

    for earlier in [None, Some("later"), Some(&*id)] {
        let answer = project.ask("user", earlier).await;
        assert_eq!(is_on(&answer, "one"), expected("one", &cut(&id)));
        assert_eq!(is_on(&answer, "two"), expected("two", &fits));
    }
}

/// All visitors without cookies share this id, so stored it is nobody's.
#[tokio::test]
async fn the_id_of_cookieless_visitors_is_not_used() {
    const COOKIELESS: &str = "$posthog_cookieless";
    let project = Project::start().await;
    let mut users = (0..).map(|number| format!("user-{number}"));
    let user = users.find(|user| expected("one", user) != expected("one", COOKIELESS));
    let user = user.unwrap();
    let person = project.person(&[&user]).await;
    remember(&project, person, "one", COOKIELESS).await;
    remember(&project, person, "two", "kept").await;
    let answer = project.ask(&user, None).await;
    assert_eq!(is_on(&answer, "one"), expected("one", &user));
    assert_eq!(is_on(&answer, "two"), expected("two", "kept"));

    let earlier = unlike("one", COOKIELESS);
    let answer = project.ask(&user, Some(&earlier)).await;
    assert_eq!(is_on(&answer, "one"), expected("one", &earlier));
    let stored = project.overrides(person).await;
    assert_eq!(
        stored,
        [("one".into(), earlier), ("two".into(), "kept".into())]
    );
}

/// Both ids belong to persons with a stored id. The one who is logged in counts.
#[tokio::test]
async fn the_person_of_the_distinct_id_goes_first() {
    let project = Project::start().await;
    let other = unlike("one", "mine");
    // In both orders of the persons in the database.
    for (user, anonymous, user_first) in [("u1", "a1", true), ("u2", "a2", false)] {
        let (first, second) = match user_first {
            true => (user, anonymous),
            false => (anonymous, user),
        };
        for distinct_id in [first, second] {
            let person = project.person(&[distinct_id]).await;
            let id = if distinct_id == user { "mine" } else { &other };
            for key in ["one", "two"] {
                remember(&project, person, key, id).await;
            }
        }
        let answer = project.ask(user, Some(anonymous)).await;
        assert_eq!(is_on(&answer, "one"), expected("one", "mine"), "{user}");
    }
}

/// The person of the earlier id is deleted while a request stores ids for both, and
/// another request stores its own before the first tries again.
#[tokio::test]
async fn a_parallel_write_during_the_second_attempt() {
    let project = Project::start().await;
    let postgres = &project.context.postgres;
    let team = project.team.id;
    let other = unlike("one", "earlier");
    let gone = project.person(&["earlier"]).await;
    let user = project.person(&["user"]).await;
    let pause = || tokio::time::sleep(Duration::from_millis(200));

    let mut merge = postgres.begin().await.unwrap();
    for statement in [
        "DELETE FROM person_distinct_ids WHERE team_id = $1 AND person_id = $2",
        "DELETE FROM persons WHERE team_id = $1 AND id = $2",
    ] {
        let statement = sqlx::query(statement).bind(team).bind(gone);
        statement.execute(&mut *merge).await.unwrap();
    }
    let answer = async { project.ask("user", Some("earlier")).await };
    let events = async {
        // The request waits for the deletion, and this insert for the request.
        pause().await;
        let insert = async {
            let mut transaction = postgres.begin().await.unwrap();
            for key in ["one", "two"] {
                sqlx::query("INSERT INTO flag_hash_key_overrides VALUES ($1, $2, $3, $4)")
                    .bind(team)
                    .bind(user)
                    .bind(key)
                    .bind(&other)
                    .execute(&mut *transaction)
                    .await
                    .unwrap();
            }
            pause().await;
            transaction.commit().await.unwrap();
        };
        let end = async {
            pause().await;
            merge.commit().await.unwrap();
        };
        tokio::join!(insert, end);
    };
    let (answer, ()) = tokio::join!(answer, events);
    let stored = project.overrides(user).await;
    assert_eq!(stored[0].1, other, "the other request was first");
    assert_eq!(is_on(&answer, "one"), expected("one", &other), "{answer}");
}

/// A document of another type is as good as none.
#[tokio::test]
async fn properties_that_are_no_object() {
    let project = Project::start().await;
    let by_plan = json!({"groups": [{"properties": [
        {"key": "plan", "type": "person", "value": "pro", "operator": "is_not"}]}]});
    flag(&project.context, &project.team, "by-plan", by_plan).await;
    let by_size = json!({"aggregation_group_type_index": 0, "groups": [{"properties": [
        {"key": "size", "type": "group", "group_type_index": 0, "value": 1, "operator": "is_not"}]}]});
    flag(&project.context, &project.team, "by-size", by_size).await;
    let person = project.person(&["user"]).await;
    let postgres = &project.context.postgres;
    for (statement, id) in [
        (
            "UPDATE persons SET properties = '[1]' WHERE team_id = $1 AND id = $2",
            person,
        ),
        (
            "INSERT INTO group_types (project_id, type_index, group_type) SELECT $2, 0, 'company' WHERE $1 > 0",
            project.team.project_id.0,
        ),
        (
            "INSERT INTO groups (team_id, type_index, group_key, properties, created_at) SELECT $1, 0, 'x', '\"text\"', now() WHERE $2 > 0",
            1,
        ),
    ] {
        sqlx::query(statement)
            .bind(project.team.id)
            .bind(id)
            .execute(postgres)
            .await
            .unwrap();
    }
    let body =
        json!({"token": project.team.api_token, "distinct_id": "user", "groups": {"company": "x"}});
    let request = Request::post("/flags/?v=2")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = project.router.clone().oneshot(request).await.unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let answer: Value = serde_json::from_slice(&body).unwrap();
    assert!(
        is_on(&answer, "by-plan") && is_on(&answer, "by-size"),
        "{answer}"
    );
}

impl Project {
    /// The same team, with the database behind a gate.
    fn behind(&self, gate: &Gate) -> Self {
        let router = app_flags::routes().split_for_parts().0;
        Self {
            context: gate.context.clone(),
            router: router.with_state(gate.context.clone()),
            team: self.team.clone(),
        }
    }

    async fn status(&self) -> u16 {
        let body = json!({"token": self.team.api_token, "distinct_id": "user"});
        let request = Request::post("/flags/?v=2").header("content-type", "application/json");
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        response.status().as_u16()
    }

    /// Without a word to the server, as another process does it.
    async fn execute(&self, statement: &'static str) {
        let query = sqlx::query(statement).bind(self.team.id);
        query.execute(&self.context.postgres).await.unwrap();
    }
}

/// A flag that was switched off must not stay on. With an error, SDKs keep their last
/// values and ask again.
#[tokio::test]
async fn a_known_change_that_cannot_be_read_is_an_error() {
    let project = Project::start().await;
    let gate = Gate::new(&project).await;
    let slow = project.behind(&gate);
    assert_eq!(slow.status().await, 200);
    project
        .execute("UPDATE feature_flags SET active = false WHERE team_id = $1")
        .await;
    store::store().changed(project.team.id);
    gate.open.send_replace(false);
    let start = Instant::now();
    assert_eq!(slow.status().await, 503);
    assert!(start.elapsed() < Duration::from_millis(2500));

    // The same if the read fails: what is known does not count as current after that.
    let broken = testing::context_with(vec![project.team.clone()]);
    broken.postgres.close().await;
    store::store().changed(project.team.id);
    for _ in 0..3 {
        let deadline = Deadline::default();
        let definitions = store::store().definitions(&broken, &project.team, deadline);
        assert!(definitions.await.is_err());
    }
    gate.open.send_replace(true);
    let definitions = gate.definitions(&project.team).await;
    assert!(definitions.flags.iter().all(|flag| !flag.active));
}

/// What a read returns is as old as its start.
#[tokio::test]
async fn a_slow_read_is_old_when_it_ends() {
    let project = Project::start().await;
    let gate = Arc::new(Gate::new(&project).await);
    sqlx::query("SELECT 1")
        .execute(&gate.context.postgres)
        .await
        .unwrap();
    gate.close_on_statement.store(true, Ordering::SeqCst);
    let (early, team) = (Arc::clone(&gate), project.team.clone());
    let early = tokio::spawn(async move {
        let deadline = Deadline::after(Duration::from_secs(10));
        let definitions = store::store().definitions(&early.context, &team, deadline);
        definitions.await.unwrap().flags.len()
    });
    grow_old().await;
    flag(&project.context, &project.team, "new", half()).await;
    gate.open.send_replace(true);
    assert_eq!(early.await.unwrap(), 2);
    assert_eq!(gate.definitions(&project.team).await.flags.len(), 3);
}

#[tokio::test]
async fn a_slow_read_does_not_replace_newer_definitions() {
    let project = Project::start().await;
    let gate = Arc::new(Gate::new(&project).await);
    sqlx::query("SELECT 1")
        .execute(&gate.context.postgres)
        .await
        .unwrap();
    gate.close_on_statement.store(true, Ordering::SeqCst);
    let (early, team) = (Arc::clone(&gate), project.team.clone());
    let early = tokio::spawn(async move { early.definitions(&team).await.flags.len() });
    tokio::time::sleep(Duration::from_millis(300)).await;

    flag(&project.context, &project.team, "new", half()).await;
    store::store().changed(project.team.id);
    let load = async || {
        let deadline = Deadline::default();
        let definitions = store::store().definitions(&project.context, &project.team, deadline);
        definitions.await.unwrap()
    };
    let newer = load().await;
    assert_eq!(newer.flags.len(), 3);
    gate.open.send_replace(true);
    assert_eq!(early.await.unwrap(), 2);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(Arc::ptr_eq(&newer, &load().await));
}

/// Postgres can store JSON that serde cannot hold. It is not the same as null.
#[tokio::test]
async fn documents_that_serde_cannot_hold() {
    let project = Project::start().await;
    let deep = format!("{}{}", "[".repeat(140), "]".repeat(140));
    for (key, value) in [("number", "9".repeat(401)), ("deep", deep)] {
        let filters = format!(r#"{{"groups": [{{}}], "x": {value}}}"#);
        sqlx::query("INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3::jsonb)")
            .bind(project.team.id)
            .bind(key)
            .bind(filters)
            .execute(&project.context.postgres)
            .await
            .unwrap();
        store::store().changed(project.team.id);
        let answer = project.ask("user", None).await;
        assert_eq!(answer["errorsWhileComputingFlags"], true, "{key}");
        let flags = answer["flags"].as_object().unwrap();
        assert_eq!(Vec::from_iter(flags.keys()), ["one", "two"]);
        project
            .execute("DELETE FROM feature_flags WHERE team_id = $1 AND key IN ('number', 'deep')")
            .await;

        // A cohort without filters has no members. Of this one nobody knows.
        let filters = format!(r#"{{"properties": {{"type": "OR", "values": []}}, "x": {value}}}"#);
        let cohort: i64 = sqlx::query_scalar(
            "INSERT INTO cohorts (project_id, name, filters) VALUES ($1, 'large', $2::jsonb) \
             RETURNING id",
        )
        .bind(project.team.project_id)
        .bind(filters)
        .fetch_one(&project.context.postgres)
        .await
        .unwrap();
        let member = json!({"key": "id", "type": "cohort", "value": cohort, "operator": "in"});
        // PostHog reads all cohorts at once, so an earlier condition does not help.
        let filters = json!({"groups": [{"properties": []}, {"properties": [member]}]});
        flag(&project.context, &project.team, key, filters).await;
        store::store().changed(project.team.id);
        let answer = project.ask("user", None).await;
        let reason = &answer["flags"][key]["reason"]["code"];
        assert_eq!(reason, "internal_error", "{answer}");
        assert_eq!(answer["flags"][key]["enabled"], false);
        assert_ne!(answer["flags"]["one"]["failed"], true);
        assert_eq!(answer["flags"][key]["failed"], true, "{answer}");
        assert_eq!(answer["errorsWhileComputingFlags"], true);
        // SDKs that evaluate themselves are not given a cohort without conditions.
        let deadline = Deadline::default();
        let local = store::store().local(&project.context, &project.team, deadline);
        let local: Value = serde_json::from_slice(&local.await.unwrap().body).unwrap();
        assert_eq!(local["cohorts"], json!({}));
        assert_eq!(local["flags"].as_array().unwrap().len(), 2, "{local}");
        project
            .execute("DELETE FROM feature_flags WHERE team_id = $1 AND key IN ('number', 'deep')")
            .await;
        // Others who use this database could not read it either.
        sqlx::query("DELETE FROM cohorts WHERE id = $1")
            .bind(cohort)
            .execute(&project.context.postgres)
            .await
            .unwrap();
    }
}

/// With `false`, SDKs clear their stored flags.
#[tokio::test]
async fn enabled_flags_count_even_if_they_cannot_be_read() {
    let project = Project::start().await;
    let has_flags = async || {
        store::store().changed(project.team.id);
        let mut found = Vec::new();
        for disabled in [false, true] {
            let body = json!({"token": project.team.api_token, "distinct_id": "user",
                              "disable_flags": disabled});
            let request =
                Request::post("/flags/?v=2&config=true").header("content-type", "application/json");
            let request = request.body(Body::from(body.to_string())).unwrap();
            let response = project.router.clone().oneshot(request).await.unwrap();
            let body = response.into_body().collect().await.unwrap().to_bytes();
            let answer: Value = serde_json::from_slice(&body).unwrap();
            found.push(answer["hasFeatureFlags"].as_bool().unwrap());
        }
        found
    };
    assert_eq!(has_flags().await, [true, true]);
    project
        .execute(r#"UPDATE feature_flags SET filters = '{"groups": null}' WHERE team_id = $1"#)
        .await;
    assert_eq!(has_flags().await, [true, true]);
    project
        .execute("UPDATE feature_flags SET active = false WHERE team_id = $1")
        .await;
    assert_eq!(has_flags().await, [false, false]);
}

/// The database answers, but the new patterns take seconds to compile.
#[tokio::test]
async fn known_flags_are_used_while_patterns_are_compiled() {
    let project = Project::start().await;
    assert_eq!(project.status().await, 200);
    let properties: Vec<Value> = (0..40)
        .map(|index| {
            json!({"key": "a", "type": "person", "operator": "regex",
                   "value": format!("(?!y)\\w{{5}}{index}")})
        })
        .collect();
    let heavy = json!({"groups": [{"properties": properties}]});
    flag(&project.context, &project.team, "heavy", heavy).await;
    store::store().changed(project.team.id);
    let start = Instant::now();
    let load = async || {
        let deadline = Deadline::default();
        let definitions = store::store().definitions(&project.context, &project.team, deadline);
        definitions.await.unwrap().flags.len()
    };
    let first = load().await;
    println!("{first} flags after {:?}", start.elapsed());
    assert_eq!(first, 2);
    assert!(
        start.elapsed() < Duration::from_millis(900),
        "{:?}",
        start.elapsed()
    );
    while load().await != 3 {
        assert!(start.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    println!("compiled after {:?}", start.elapsed());
}
