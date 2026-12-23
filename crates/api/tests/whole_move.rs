//! The whole move from a PostHog with made-up data, as `docs/migration.md` tells it, in seven
//! steps: `copy` (check and first copy), `mirror`, `history` (with changes there and a second
//! copy), `ask` (verify with insights and flags over HTTP), `finish` (cutover, events
//! after it), `back` (whole_move/back.rs: clients that go back and come again) and `issues`
//! (tests/differential/moved_issues.py). Prints the time and the memory of each command.
//!
//! With `REFERENCE_CREDENTIALS` it moves the reference PostHog. Each step saves its result in
//! `$LANE_DIR/whole_move` and is left out the next time, so it goes on after a stop:
//!   WHOLE_MOVE=copy,mirror <this test> --ignored --nocapture real
//! `WHOLE_MOVE_FRESH=1` starts again. Without it the fixtures and a small stand-in for the
//! old server take its place: `dry_run`.
#![allow(clippy::unwrap_used)]

#[path = "whole_move/back.rs"]
mod back;
#[path = "../../migrate/tests/common/mod.rs"]
mod common;
#[path = "whole_move/rough.rs"]
mod rough;
#[path = "whole_move/surveys.rs"]
mod surveys;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_core::clickhouse::{self, ClickHouse};
use app_core::config::{Config, Hidden};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const NAME: &str = "whole_move";
/// The only blockers that this test accepts: step, how it starts, what is in it, and why
/// it is there. Any other one fails its step.
type Expected = &'static [(&'static str, &'static str, &'static str, &'static str)];

/// The number of each is compared in `history`.
const CAUSED: Expected = &[
    (
        "history",
        "blocker persons [environment 1]",
        "are not here. New at the source",
        "persons that were made at the old address in the step `mirror`, by this test and by the \
         rehearsal of the mirror",
    ),
    (
        "history",
        "blocker persons [environment 1]",
        "lack a property that they have at the source",
        "two persons that this test has changed at the source",
    ),
];

const EXPECTED: Expected = &[(
    "copy",
    "blocker products [",
    "not all of it is copied",
    "scores, data sets and evaluations of AI, logs, traces and metrics are not copied",
)];

/// The fixtures hold what stops a migration on purpose.
const EXPECTED_DRY: Expected = &[
    (
        "copy",
        "blocker access [environment 1, single dashboard, viewer]",
        "access would widen",
        "a rule for a dashboard",
    ),
    (
        "copy",
        "blocker cohorts [5]",
        "",
        "a cohort whose oldest form means nothing",
    ),
    (
        "copy",
        "blocker files [pinned recordings]",
        "in none of the stores",
        "a pinned recording without its file",
    ),
    (
        "copy",
        "blocker flags [7]",
        "",
        "a flag with rules, which nothing here evaluates",
    ),
    (
        "copy",
        "blocker users [users 2, 5]",
        "same e-mail address",
        "two users whose addresses differ by case",
    ),
    (
        "",
        "blocker users []",
        "does not allow them",
        "the second one of these two users, at each copy",
    ),
    (
        "",
        "blocker insight numbers []",
        "give other numbers",
        "the stand-in for the old server answers every question with no rows",
    ),
];

const STEPS: [&str; 7] = [
    "copy", "mirror", "history", "ask", "finish", "back", "issues",
];

fn client(url: &str, database: &str, user: &str, password: &str) -> ClickHouse {
    ClickHouse::new(clickhouse::Config {
        url: url.into(),
        database: database.into(),
        user: user.into(),
        password: Hidden(password.into()),
        read_only: false,
    })
    .unwrap()
}

async fn until(what: &str, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..360 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("{what} did not happen");
}

async fn count(client: &ClickHouse, sql: &str) -> u64 {
    #[derive(Deserialize)]
    struct Count {
        count: u64,
    }
    client.statement(sql).rows::<Count>().await.unwrap()[0].count
}

fn event(name: &str, person: &str, properties: Value) -> Value {
    json!({"event": name, "distinct_id": person, "uuid": Uuid::now_v7(),
        "timestamp": chrono::Utc::now().to_rfc3339(), "properties": properties})
}

async fn send(url: &str, token: &str, events: &[Value]) {
    let request = Client::new().post(format!("{url}/batch/"));
    let request = request.json(&json!({"api_key": token, "batch": events}));
    assert_eq!(request.send().await.unwrap().status(), 200);
}

/// Memory of this process, which is server and tool together: the most since the last
/// call, in MB.
fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|line| line.starts_with("VmHWM"));
    let kb = line.and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok());
    // Resets it.
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    kb.unwrap_or(0) / 1024
}

/// One command at the terminal. Returns its exit code, output and findings.
async fn command(environment: &[(String, String)], args: &[&str]) -> (u8, String, Vec<String>) {
    let mut out = Vec::new();
    let is_told = std::env::var("ROUGH_SAY").is_ok();
    let say: app_migrate::cli::Say = Arc::new(move |text| {
        if is_told {
            println!("  {text}");
        }
    });
    memory();
    let start = Instant::now();
    let code = app_migrate::cli::run(
        args.iter().map(|&arg| arg.to_owned()).collect(),
        environment.to_vec(),
        &mut out,
        say,
        CancellationToken::new(),
    )
    .await;
    println!(
        "COMMAND {} | exit {code} | {:.1} s | {} MB",
        args.join(" "),
        start.elapsed().as_secs_f32(),
        memory()
    );
    let out = String::from_utf8(out).unwrap();
    let report: Value = serde_json::from_str(&out).unwrap_or_default();
    let mut findings = Vec::new();
    for found in report["findings"].as_array().into_iter().flatten() {
        let text = |name: &str| found[name].as_str().unwrap_or_default().to_owned();
        findings.push(format!(
            "{} {} [{}] {} ({})",
            text("severity"),
            text("entity"),
            text("item"),
            text("reason"),
            found["count"]
        ));
    }
    for found in &findings {
        println!("  {found}");
    }
    // Names from the schema of the source, and how many rows: what stays behind.
    for section in report["sections"].as_array().into_iter().flatten() {
        for table in section["tables"].as_array().into_iter().flatten() {
            if table["title"] == "Postgres tables with rows outside our map" {
                println!("  {}: {}", table["title"], table["rows"]);
            }
            if table["title"] == "ClickHouse tables with rows" {
                let rows = table["rows"].as_array().into_iter().flatten();
                let unread: Vec<&Value> = rows.filter(|row| row[3] != "").collect();
                println!("  ClickHouse tables that nothing reads: {unread:?}");
            }
        }
    }
    (code, out, findings)
}

/// Those that nobody expects in this step. A copy of a later step finds the same again.
fn unexpected(is_real: bool, step: &str, blockers: &[String]) -> Vec<String> {
    let lists = [CAUSED, if is_real { EXPECTED } else { EXPECTED_DRY }];
    let is_expected = |text: &String| {
        lists.iter().copied().flatten().any(|(of, start, part, _)| {
            (of.is_empty() || *of == step) && text.starts_with(start) && text.contains(part)
        })
    };
    let list = blockers.iter().filter(|text| !is_expected(text));
    list.cloned().collect()
}

async fn accept_all(environment: &[(String, String)], target: &PgPool) {
    let sql = "SELECT id FROM migration_findings WHERE severity <> 'info' AND accepted_at IS NULL";
    let ids: Vec<i64> = sqlx::query_scalar(sql).fetch_all(target).await.unwrap();
    if ids.is_empty() {
        return;
    }
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(command(environment, &args).await.0, 0);
}

fn blockers(findings: &[String]) -> Vec<&String> {
    let list = findings.iter().filter(|found| found.starts_with("blocker"));
    list.collect()
}

/// Both instances, as one step finds them.
struct World {
    is_real: bool,
    environment: Vec<(String, String)>,
    old_url: String,
    token: String,
    source: ClickHouse,
    postgres: PgPool,
    ours: ClickHouse,
    target: PgPool,
    dir: PathBuf,
    /// In all events that our server forwards. Another one for each move.
    marker: String,
    /// Of this step.
    blockers: Mutex<BTreeSet<String>>,
    /// The step that runs.
    now: Mutex<String>,
}

/// Our server while a step needs it.
struct Server {
    url: String,
    stop: CancellationToken,
    task: JoinHandle<anyhow::Result<()>>,
}

impl Server {
    async fn stop(self) {
        self.stop.cancel();
        self.task.await.unwrap().unwrap();
    }
}

fn lane(name: &str) -> String {
    std::env::var(name).unwrap()
}

fn our_clickhouse(database: &str) -> ClickHouse {
    client(
        &lane("CLICKHOUSE_URL"),
        database,
        &lane("CLICKHOUSE_USER"),
        &lane("CLICKHOUSE_PASSWORD"),
    )
}

impl World {
    /// `source` has the settings of the old instance. `name` keeps tests apart.
    async fn open(
        is_real: bool,
        name: &str,
        source: Vec<(String, String)>,
        (old_url, token): (String, String),
    ) -> Self {
        let name = if is_real {
            name.to_owned()
        } else {
            format!("{name}_dry_{}", lane("CLICKHOUSE_DATABASE"))
        };
        let dir = PathBuf::from(lane("LANE_DIR")).join(&name);
        let is_fresh = !is_real || std::env::var("WHOLE_MOVE_FRESH").is_ok();
        let base = lane("DATABASE_URL");
        let admin = PgPool::connect(&base).await.unwrap();
        if is_fresh || !dir.join("state.json").exists() {
            // Only what this test has made.
            let _ = std::fs::remove_dir_all(&dir);
            let ch = our_clickhouse(&lane("CLICKHOUSE_DATABASE"));
            for sql in [
                format!("DROP DATABASE IF EXISTS {name} SYNC"),
                format!("CREATE DATABASE {name}"),
            ] {
                ch.statement(sql).execute().await.unwrap();
            }
            let sql = format!("DROP SCHEMA IF EXISTS {name} CASCADE; CREATE SCHEMA {name}");
            let sql = sqlx::raw_sql(AssertSqlSafe(sql));
            sql.execute(&admin).await.unwrap();
        }
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let marker = dir.join("marker");
        if !marker.exists() {
            std::fs::write(&marker, format!("whole-move-{}", Uuid::now_v7().simple())).unwrap();
        }
        let marker = std::fs::read_to_string(marker).unwrap();
        let database = format!("{base}?options=-csearch_path%3D{name}");
        let target = PgPool::connect(&database).await.unwrap();
        let ours = our_clickhouse(&name);
        app_core::schema::migrate_postgres(&target).await.unwrap();
        app_core::schema::migrate_clickhouse(&target, &ours)
            .await
            .unwrap();
        let get = |wanted: &str| {
            let found = source.iter().find(|(name, _)| name == wanted);
            found.map(|(_, value)| value.clone()).unwrap_or_default()
        };
        let old = client(
            &get("MIGRATE_SOURCE_CLICKHOUSE_URL"),
            &get("MIGRATE_SOURCE_CLICKHOUSE_DATABASE"),
            &get("MIGRATE_SOURCE_CLICKHOUSE_USER"),
            &get("MIGRATE_SOURCE_CLICKHOUSE_PASSWORD"),
        );
        let postgres = get("MIGRATE_SOURCE_POSTGRES_URL");
        let postgres = PgPool::connect(&postgres).await.unwrap();
        let mut environment: Vec<(String, String)> = [
            ("PUBLIC_URL", "http://new.example.test".into()),
            ("DATA_DIR", dir.join("data").to_str().unwrap().to_owned()),
            (
                "SECRET_KEY",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            ),
            ("DATABASE_URL", database),
            ("CLICKHOUSE_URL", lane("CLICKHOUSE_URL")),
            ("CLICKHOUSE_USER", lane("CLICKHOUSE_USER")),
            ("CLICKHOUSE_PASSWORD", lane("CLICKHOUSE_PASSWORD")),
            ("CLICKHOUSE_DATABASE", name),
            ("MIGRATE_MAX_LOAD", "1000".into()),
            ("MIGRATE_MAX_MERGES", "1000".into()),
            ("MIGRATE_MIN_FREE_MEMORY_MB", "1".into()),
        ]
        .map(|(name, value)| (name.to_owned(), value))
        .to_vec();
        environment.extend(source);
        Self {
            is_real,
            environment,
            old_url,
            token,
            source: old,
            postgres,
            ours,
            target,
            dir,
            marker,
            blockers: Mutex::default(),
            now: Mutex::default(),
        }
    }

    async fn server(&self, is_mirrored: bool) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mut settings: BTreeMap<String, String> = self.environment.iter().cloned().collect();
        if is_mirrored {
            settings.insert("MIRROR_URL".into(), self.old_url.clone());
            settings.insert("MIRROR_MARKER".into(), self.marker.clone());
        }
        let config = Config::read(|name| settings.get(name).cloned()).unwrap();
        let stop = CancellationToken::new();
        let task = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
        until("ready", async || {
            let answer = Client::new().get(format!("{url}/_ready")).send().await;
            answer.is_ok_and(|answer| answer.status().is_success())
        })
        .await;
        Server { url, stop, task }
    }

    /// A command that reports. The fixtures hold what stops a migration on purpose.
    async fn run(&self, args: &[&str]) -> Vec<String> {
        let args = [args, &["--format", "json"]].concat();
        let (code, _, found) = command(&self.environment, &args).await;
        // One session with the real one shall find all there is. The blockers are in the result.
        let allowed: &[u8] = if self.is_real {
            &[0, 1, 3, 4]
        } else {
            &[0, 3, 4]
        };
        assert!(allowed.contains(&code), "{args:?}: {:#?}", blockers(&found));
        let mut all = self.blockers.lock().unwrap();
        all.extend(blockers(&found).into_iter().cloned());
        found
    }

    /// Warnings, and the blockers that are expected.
    async fn accept(&self) {
        let sql = "SELECT 'blocker ' || entity || ' [' || item || '] ' || reason || ' (' || count || ')' \
                   FROM migration_findings WHERE severity = 'blocker' AND accepted_at IS NULL";
        let open: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(&self.target)
            .await
            .unwrap();
        let step = self.now.lock().unwrap().clone();
        let unexpected = unexpected(self.is_real, &step, &open);
        assert!(
            unexpected.is_empty(),
            "nobody expects these in {step}, so they are not accepted: {unexpected:#?}"
        );
        accept_all(&self.environment, &self.target).await;
    }

    async fn sent(&self, run: &Uuid) -> u64 {
        let sql = "SELECT uniqExact(uuid) AS count FROM sharded_events \
                   WHERE JSONExtractString(properties, 'run') = {run:String}";
        let sql = sql.replace("{run:String}", &format!("'{run}'"));
        count(&self.source, &sql).await
    }

    fn saved(&self) -> Value {
        let text = std::fs::read(self.dir.join("state.json")).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_else(|_| json!({}))
    }

    async fn step(&self, name: &str) {
        let mut state = self.saved();
        if state.get(name).is_some() {
            println!("STEP {name} was done before: {}", state[name]);
            return;
        }
        self.blockers.lock().unwrap().clear();
        name.clone_into(&mut self.now.lock().unwrap());
        let start = Instant::now();
        let more = match name {
            "copy" => self.copy().await,
            "mirror" => self.mirror().await,
            "history" => self.history().await,
            "ask" => self.ask().await,
            "finish" => self.finish().await,
            "back" => self.back().await,
            _ => self.issues().await,
        };
        let seconds = start.elapsed().as_secs();
        println!("STEP {name} done in {seconds} s: {more}");
        let blockers = self.blockers.lock().unwrap().clone();
        println!("STEP {name} blockers: {blockers:#?}");
        let list: Vec<String> = blockers.iter().cloned().collect();
        let unexpected = unexpected(self.is_real, name, &list);
        assert!(
            unexpected.is_empty(),
            "nobody expects these in {name}: {unexpected:#?}"
        );
        state[name] = json!({"seconds": seconds, "result": more, "blockers": blockers});
        // As a whole, so that a stop leaves the old one.
        let path = self.dir.join("state.new");
        std::fs::write(&path, state.to_string()).unwrap();
        std::fs::rename(path, self.dir.join("state.json")).unwrap();
    }

    async fn copy(&self) -> Value {
        self.run(&["check"]).await;
        self.accept().await;
        self.run(&["copy"]).await;
        self.accept().await;
        json!({"persons": self.persons().await})
    }

    async fn persons(&self) -> i64 {
        let sql = sqlx::query_scalar("SELECT count(*) FROM persons");
        sql.fetch_one(&self.target).await.unwrap()
    }

    /// Clients send here now, and some still to the old address. The tokens are the same.
    async fn mirror(&self) -> Value {
        let server = self.server(true).await;
        let run = Uuid::now_v7();
        let mut there = Vec::new();
        for n in 0..20 {
            let properties = json!({"run": run, "$set": {"n": n}});
            there.push(event("late there", &format!("late-{}", n % 4), properties));
        }
        send(&self.old_url, &self.token, &there).await;
        let mut here = Vec::new();
        for n in 0..200 {
            here.push(event(
                ["opened", "clicked", "ünï 🦔"][n % 3],
                &format!("new-{}", n % 7),
                json!({"n": n, "run": run, "$set": {"last": n % 5}}),
            ));
        }
        let anonymous = json!({"run": run, "$anon_distinct_id": "new-1"});
        here.push(event("$identify", "ann@example.com", anonymous));
        for part in here.chunks(50) {
            send(&server.url, &self.token, part).await;
        }
        let all = (there.len() + here.len()) as u64;
        until("the events at the old one", async || {
            self.sent(&run).await == all
        })
        .await;
        let live = format!(
            "SELECT uniqExact(uuid) AS count FROM events \
             WHERE JSONExtractString(properties, 'run') = '{run}'"
        );
        until("our events", async || {
            count(&self.ours, &live).await == here.len() as u64
        })
        .await;
        server.stop().await;
        json!({"there": there.len(), "here": here.len()})
    }

    /// Persons of the source that are not here, with one of their distinct ids.
    async fn only_there(&self) -> Vec<(Uuid, String)> {
        let sql = "SELECT p.uuid, min(d.distinct_id) FROM posthog_person p \
                   JOIN posthog_persondistinctid d ON d.person_id = p.id \
                   WHERE p.team_id = 1 AND NOT p.is_deleted GROUP BY 1";
        let there: Vec<(Uuid, String)> =
            sqlx::query_as(sql).fetch_all(&self.postgres).await.unwrap();
        let here: BTreeSet<Uuid> = sqlx::query_scalar("SELECT uuid FROM persons")
            .fetch_all(&self.target)
            .await
            .unwrap()
            .into_iter()
            .collect();
        let there = there.into_iter();
        there.filter(|(person, _)| !here.contains(person)).collect()
    }

    /// The history, then weeks later: changes at the source without an event.
    async fn history(&self) -> Value {
        for part in ["--events", "--recordings"] {
            self.run(&["copy", part]).await;
        }
        let changed = sqlx::query(
            "UPDATE posthog_person SET properties = properties || jsonb_build_object($1::text, true) \
             WHERE id IN (SELECT id FROM posthog_person p WHERE NOT EXISTS (SELECT 1 \
                 FROM posthog_persondistinctid d WHERE d.person_id = p.id \
                 AND d.distinct_id LIKE 'late-%') ORDER BY id LIMIT 2)",
        );
        // Another name each time, so that this step can start again.
        let changed = changed.bind(format!("changed_{}", Uuid::now_v7().simple()));
        let changed = changed.execute(&self.postgres).await.unwrap();
        assert_eq!(changed.rows_affected(), 2);
        let new = self.only_there().await;
        let odd = new.iter().filter(|(_, id)| {
            // This test, and the rehearsal of the mirror.
            let ours = ["late-", "new-", "ann", "bob", "person-"];
            !ours.iter().any(|start| id.starts_with(start))
        });
        let odd: Vec<&Uuid> = odd.map(|(person, _)| person).collect();
        assert!(
            odd.is_empty(),
            "persons that this test did not make are not here: {odd:?}"
        );
        let found = self.run(&["verify"]).await;
        for (text, number) in [("are not here", new.len()), ("lack a property", 2)] {
            let is_it = |found: &String| {
                found.starts_with("blocker persons")
                    && found.contains(text)
                    && found.ends_with(&format!("({number})"))
            };
            assert!(
                found.iter().any(is_it),
                "{number} persons {text}: {found:#?}"
            );
        }
        println!(
            "CAUSED {} persons that are only at the source, 2 changed there",
            new.len()
        );

        // Copied, and then deleted at the source.
        self.run(&["copy"]).await;
        let person = "SELECT person_id::bigint FROM posthog_persondistinctid \
                      WHERE distinct_id = 'late-0'";
        let person: Option<i64> = sqlx::query_scalar(person)
            .fetch_optional(&self.postgres)
            .await
            .unwrap();
        // None: this step was stopped after it.
        if let Some(person) = person {
            for sql in [
                "DELETE FROM posthog_persondistinctid WHERE person_id = $1",
                "DELETE FROM posthog_person WHERE id = $1",
            ] {
                let delete = sqlx::query(sql).bind(person);
                delete.execute(&self.postgres).await.unwrap();
            }
        }
        self.run(&["copy"]).await;
        let gone = "SELECT count(*) FROM person_distinct_ids WHERE distinct_id = 'late-0'";
        let gone: i64 = sqlx::query_scalar(gone)
            .fetch_one(&self.target)
            .await
            .unwrap();
        assert_eq!(gone, 0, "somebody who was deleted there is still here");
        self.run(&["verify", "--events"]).await;
        self.run(&["verify", "--recordings"]).await;
        // What this step has caused is copied by now. Without this the findings from above stay
        // open, and `finish` works only after `ask`.
        let found = self.run(&["verify"]).await;
        let mut persons = found
            .iter()
            .filter(|one| one.starts_with("blocker persons"));
        assert_eq!(persons.next(), None, "still open after the last copy");
        json!({"persons": self.persons().await})
    }

    /// Insights and flags, asked at both servers: for today, and for the time in which the
    /// reference has most of its events.
    async fn ask(&self) -> Value {
        let server = self.server(false).await;
        let mut environment = self.environment.clone();
        for (name, value) in [
            ("MIGRATE_SOURCE_API_URL", &self.old_url),
            ("MIGRATE_TARGET_API_URL", &server.url),
        ] {
            environment.push((name.into(), value.clone()));
        }
        let today = chrono::Utc::now().date_naive().to_string();
        let mut all = Vec::new();
        // The last one stays, and the cutover looks at it. So that one asks for flags.
        for time in [
            &["--to", &today][..],
            &["--from", "2026-10-12", "--to", "2026-11-03", "--old-flags"],
        ] {
            let args = [&["verify", "--format", "json"], time].concat();
            let (code, out, found) = command(&environment, &args).await;
            assert!([0, 1, 3, 4].contains(&code), "verify: {code}");
            for text in ["were not compared: that needs", "was not asked"] {
                assert!(!found.iter().any(|f| f.contains(text)), "{found:#?}");
            }
            { self.blockers.lock().unwrap() }.extend(blockers(&found).into_iter().cloned());
            let report: Value = serde_json::from_str(&out).unwrap();
            all.push(self.compared(&report, time.contains(&"--old-flags")));
        }
        // Its findings do not stop the move: the later steps have to be seen too.
        self.look(&server.url, "AFTER_MOVE").await;
        server.stop().await;
        json!(all)
    }

    /// Lets a program look at both servers, as a team does after the move:
    /// `AFTER_MOVE=<tests/reference/after-move>`. It gets a file for each server.
    async fn look(&self, url: &str, name: &str) -> bool {
        let Ok(program) = std::env::var(name) else {
            return true;
        };
        let old = std::env::var("REFERENCE_CREDENTIALS").unwrap();
        let read = std::fs::read(&old).unwrap();
        let mut credentials: Value = serde_json::from_slice(&read).unwrap();
        credentials["base_url"] = url.into();
        credentials["product"] = "analytics".into();
        let new = self.dir.join("new.json");
        std::fs::write(&new, credentials.to_string()).unwrap();
        let run = tokio::task::spawn_blocking(move || {
            let mut command = std::process::Command::new("bash");
            command.arg(program).arg(old).arg(new).status().unwrap()
        });
        let status = run.await.unwrap();
        println!("LOOKED {name} {status}");
        status.success()
    }

    /// New exceptions belong to the issues that were moved. `AFTER_ALL=<a script>`, as in
    /// [`look`](Self::look). It is the last step, because it sends events that are only here.
    async fn issues(&self) -> Value {
        let server = self.server(false).await;
        let is_fine = self.look(&server.url, "AFTER_ALL").await;
        server.stop().await;
        assert!(is_fine, "an error did not stay in its issue, see above");
        json!({})
    }

    /// Prints what verify has compared, and wants that it was something.
    fn compared(&self, report: &Value, has_old_flags: bool) -> Value {
        let table = |id: &str, title: &str| -> Vec<Value> {
            let sections = report["sections"].as_array().into_iter().flatten();
            let of = sections.filter(|section| section["id"] == id);
            let tables = of.flat_map(|section| section["tables"].as_array().into_iter().flatten());
            let rows = tables.filter(|table| table["title"] == title);
            rows.flat_map(|table| table["rows"].as_array().cloned().unwrap_or_default())
                .collect()
        };
        let sum = |rows: &[Value], column: usize| -> i64 {
            rows.iter().map(|row| row[column].as_i64().unwrap()).sum()
        };
        let kinds = table("insights", "Numbers of insights");
        for row in &kinds {
            println!("insights (kind, all, compared, equal, not empty): {row}");
        }
        let flags = table("flags", "Flags");
        let insights = [1, 2, 3, 4].map(|n| sum(&kinds, n));
        let flags = [2, 3, 5, 6].map(|n| sum(&flags, n));
        println!(
            "COMPARED {} of {} insights, {} equal, {} not empty; {} flags for {} persons with the \
             rows of the source, and at the old server for {} persons, {} results",
            insights[1],
            insights[0],
            insights[2],
            insights[3],
            flags[0],
            flags[1],
            flags[2],
            flags[3]
        );
        let mut differ = Vec::new();
        for (id, title) in [
            ("flags", "Flags with another result"),
            ("insights", "Insights that differ"),
            ("insights", "First difference of an insight"),
        ] {
            for row in table(id, title) {
                println!("{title}: {row}");
                differ.push(format!("{title}: {row}"));
            }
        }
        // Also those which verify only warns of. The stand-in answers with no rows.
        assert!(
            !self.is_real || differ.is_empty(),
            "other answers than at the source: {differ:#?}"
        );
        assert!(
            insights[1] > 0 && flags[0] > 0 && flags[1] > 0,
            "nothing was compared"
        );
        if has_old_flags {
            assert!(flags[2] > 0, "the old server gave no results of flags");
            // The stand-in for it knows no flags, and has no events in that time.
            assert!(
                !self.is_real || flags[3] > 0 && insights[3] > 0,
                "no flag was compared at the old server, or all insights are empty"
            );
        }
        json!({"insights": insights, "flags": flags})
    }

    async fn finish(&self) -> Value {
        let server = self.server(true).await;
        self.accept().await;
        let (_, out, _) = command(&self.environment, &["cutover"]).await;
        println!("{out}");
        let mut rounds = 0;
        // The last copy can find something new, which a person then looks at.
        while app_core::migration::is_open(&self.target).await.unwrap() {
            rounds += 1;
            let (code, out, _) = command(&self.environment, &["cutover", "--finish"]).await;
            println!("{out}");
            if code == 0 {
                break;
            }
            assert!(rounds < 4, "the cutover does not end");
            self.accept().await;
        }
        assert!(!app_core::migration::is_open(&self.target).await.unwrap());

        // Forwarded events are at the old one if somebody goes back, and so is the person.
        let after = |run| vec![event("after the cutover", "after-1", json!({"run": run}))];
        let forwarded = Uuid::now_v7();
        send(&server.url, &self.token, &after(forwarded)).await;
        until("the event after the cutover", async || {
            self.sent(&forwarded).await == 1
        })
        .await;
        server.stop().await;
        // Without the mirror they are only here. The guide says so.
        let server = self.server(false).await;
        let kept = Uuid::now_v7();
        let only_here = after(kept);
        send(&server.url, &self.token, &only_here).await;
        let here = format!(
            "SELECT uniqExact(uuid) AS count FROM events \
             WHERE JSONExtractString(properties, 'run') IN ('{forwarded}', '{kept}')"
        );
        until("both events here", async || {
            count(&self.ours, &here).await == 2
        })
        .await;
        assert_eq!(self.sent(&kept).await, 0);
        server.stop().await;
        let (code, out, _) = command(&self.environment, &["rollback"]).await;
        println!("{out}");
        assert_eq!(code, 3, "something is only here");
        let kept = only_here[0]["uuid"].as_str().unwrap();
        assert!(out.contains(": 1 events") && out.contains(kept), "{out}");
        json!({"rounds": rounds})
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostHog"]
async fn real() {
    let file = std::env::var("REFERENCE_CREDENTIALS").unwrap();
    let old: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let of = |name: &str| old[name].as_str().unwrap().to_owned();
    let buckets = format!("{},{}", of("s3_bucket_recordings"), of("s3_bucket_files"));
    let source = [
        ("POSTGRES_URL", of("postgres_url")),
        ("CLICKHOUSE_URL", of("clickhouse_url")),
        ("CLICKHOUSE_USER", "default".into()),
        ("CLICKHOUSE_DATABASE", of("clickhouse_database")),
        ("STORE_1_NAME", "seaweedfs".into()),
        ("STORE_1_ENDPOINT", of("s3_endpoint")),
        ("STORE_1_ACCESS_KEY", of("s3_access_key_id")),
        ("STORE_1_SECRET_KEY", of("s3_secret_access_key")),
        ("STORE_1_BUCKETS", buckets),
        ("SECRET_KEY", of("secret_key")),
        ("ENCRYPTION_SALT_KEYS", of("encryption_salt_keys")),
        ("API_KEY", of("api_key")),
    ];
    let source = source.map(|(name, value)| (format!("MIGRATE_SOURCE_{name}"), value));
    let world = World::open(true, NAME, source.to_vec(), (of("base_url"), of("token"))).await;
    let wanted = std::env::var("WHOLE_MOVE").unwrap_or_else(|_| STEPS.join(","));
    let unknown = wanted.split(',').find(|one| !STEPS.contains(one));
    assert!(
        unknown.is_none(),
        "WHOLE_MOVE: no step {unknown:?}, only {STEPS:?}"
    );
    for step in STEPS {
        if wanted.split(',').any(|one| one == step) {
            world.step(step).await;
        }
    }
}

/// Takes events like PostHog and stores them where it does, at once.
#[derive(Clone)]
struct StandIn {
    postgres: PgPool,
    clickhouse: String,
    database: String,
    /// A store for recordings.
    store: PathBuf,
    /// The same store over HTTP, for `stand_in`.
    copy: Option<String>,
    trouble: Arc<Trouble>,
}

/// What is wrong with the old server for a while.
#[derive(Default)]
struct Trouble {
    /// 1: takes nothing. 2: of three requests with events, two get no answer, although one of
    /// these is stored.
    kind: AtomicU64,
    requests: AtomicU64,
    /// Milliseconds before each answer.
    slow: AtomicU64,
}

impl StandIn {
    /// By the clock of its database: ours can be another one.
    async fn now(&self) -> String {
        let ask = Client::new()
            .post(&self.clickhouse)
            .header("x-clickhouse-user", &self.database)
            .header("x-clickhouse-key", common::PASSWORD)
            .body("SELECT toString(now64(6, 'UTC'))");
        let now = ask.send().await.unwrap().text().await.unwrap();
        now.trim().to_owned()
    }

    async fn insert(&self, table: &str, rows: String) {
        let insert = Client::new()
            .post(&self.clickhouse)
            .query(&[
                ("database", self.database.as_str()),
                ("query", &format!("INSERT INTO {table} FORMAT JSONEachRow")),
            ])
            .header("x-clickhouse-user", &self.database)
            .header("x-clickhouse-key", common::PASSWORD)
            .body(rows);
        let answer = insert.send().await.unwrap();
        assert!(
            answer.status().is_success(),
            "{}",
            answer.text().await.unwrap()
        );
    }
}

fn read_json(body: &[u8]) -> Value {
    if body.starts_with(&[0x1f, 0x8b]) {
        serde_json::from_reader(flate2::read::GzDecoder::new(body)).unwrap()
    } else {
        serde_json::from_slice(body).unwrap()
    }
}

/// Stores each part of a recording as an object of its own.
async fn take_recording(State(old): State<StandIn>, body: axum::body::Bytes) -> Json<Value> {
    let body = read_json(&body);
    let list = body.as_array().cloned().unwrap_or_else(|| vec![body]);
    let mut rows = String::new();
    for event in list {
        let of = |name: &str| event["properties"][name].as_str().unwrap().to_owned();
        let data = event["properties"]["$snapshot_data"].as_array().unwrap();
        let mut text = String::new();
        let mut times = Vec::new();
        for snapshot in data {
            text += &format!("{}\n", json!([of("$window_id"), snapshot]));
            times.push(snapshot["timestamp"].as_i64().unwrap());
        }
        let block = snap::raw::Encoder::new().compress_vec(text.as_bytes());
        let block = block.unwrap();
        let random = &Uuid::new_v4().simple().to_string()[..16];
        let millis = chrono::Utc::now().timestamp_millis();
        let name = format!("session_recordings/30d/{millis}-{random}");
        std::fs::write(old.store.join("posthog").join(&name), &block).unwrap();
        if let Some(copy) = &old.copy {
            let put = Client::new().put(format!("{copy}/buckets/posthog/{name}"));
            let put = put.body(block.clone()).send().await.unwrap();
            assert!(put.status().is_success(), "{}", put.status());
        }
        let time = |millis: Option<&i64>| {
            let time = chrono::DateTime::from_timestamp_millis(*millis.unwrap()).unwrap();
            time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
        };
        let (first, last) = (time(times.iter().min()), time(times.iter().max()));
        let row = json!({
            "session_id": of("$session_id"), "team_id": 1, "distinct_id": of("distinct_id"),
            "min_first_timestamp": first, "max_last_timestamp": last,
            "block_first_timestamps": [first], "block_last_timestamps": [last],
            "block_urls": [format!("s3://posthog/{name}?range=bytes=0-{}", block.len() - 1)],
            "event_count": data.len(), "retention_period_days": 30,
            "_timestamp": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        });
        rows += &format!("{row}\n");
    }
    old.insert("sharded_session_replay_events", rows).await;
    Json(json!({"status": 1}))
}

/// Two requests must not make the same person.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn take(
    State(old): State<StandIn>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, StatusCode> {
    let trouble = &old.trouble;
    tokio::time::sleep(Duration::from_millis(trouble.slow.load(SeqCst))).await;
    let request = trouble.requests.fetch_add(1, SeqCst) % 3;
    let answer = match (trouble.kind.load(SeqCst), request) {
        (1, _) | (2, 0) => return Err(StatusCode::SERVICE_UNAVAILABLE),
        (2, 1) => Err(StatusCode::GATEWAY_TIMEOUT),
        _ => Ok(Json(json!({"status": "Ok"}))),
    };
    let body = read_json(&body);
    let mut rows = String::new();
    let _one = ONE.lock().await;
    let list = body.as_array().or(body["batch"].as_array());
    for event in list.into_iter().flatten() {
        let id = &event["distinct_id"];
        let id = id.as_str().or(event["properties"]["distinct_id"].as_str());
        let id = id.unwrap();
        let time = event["timestamp"].as_str().unwrap();
        let time: chrono::DateTime<chrono::Utc> = time.parse().unwrap();
        let person: Uuid = sqlx::query_scalar(
            "WITH old AS (SELECT p.uuid FROM posthog_person p JOIN posthog_persondistinctid d \
                 ON d.person_id = p.id WHERE d.team_id = 1 AND d.distinct_id = $1), \
             made AS (INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, \
                 is_identified, version, is_deleted) \
                 SELECT (SELECT max(id) + 1 FROM posthog_person), $2, 1, $4, $3, false, 0, false \
                 WHERE NOT EXISTS (SELECT 1 FROM old) RETURNING id, uuid), \
             named AS (INSERT INTO posthog_persondistinctid \
                 (id, distinct_id, person_id, team_id, version, is_deleted) \
                 SELECT (SELECT max(id) + 1 FROM posthog_persondistinctid), $1, id, 1, 0, false \
                 FROM made) \
             SELECT uuid FROM old UNION ALL SELECT uuid FROM made",
        )
        .bind(id)
        .bind(Uuid::now_v7())
        .bind(match &event["properties"]["$set"] {
            Value::Null => json!({}),
            set => set.clone(),
        })
        // Of the event, as there. A deletion here can be older than its arrival.
        .bind(time)
        .fetch_one(&old.postgres)
        .await
        .unwrap();
        if let Some(anonymous) = event["properties"]["$anon_distinct_id"].as_str() {
            // The person of the other id is gone, as after a merge.
            let before: Option<i64> = sqlx::query_scalar(
                "SELECT person_id::bigint FROM posthog_persondistinctid \
                 WHERE team_id = 1 AND distinct_id = $1",
            )
            .bind(anonymous)
            .fetch_optional(&old.postgres)
            .await
            .unwrap();
            let merge = "UPDATE posthog_persondistinctid d SET person_id = p.id \
                         FROM posthog_person p WHERE p.team_id = 1 AND p.uuid = $1 \
                         AND d.team_id = 1 AND d.person_id = $2";
            let merge = sqlx::query(merge).bind(person).bind(before);
            merge.execute(&old.postgres).await.unwrap();
            let gone = "DELETE FROM posthog_person WHERE id = $1 AND uuid <> $2";
            let gone = sqlx::query(gone).bind(before).bind(person);
            gone.execute(&old.postgres).await.unwrap();
        }
        let now = old.now().await;
        let row = json!({
            "uuid": event["uuid"], "event": event["event"], "team_id": 1, "distinct_id": id,
            "properties": event["properties"].to_string(), "person_id": person,
            "person_properties": "{}", "person_mode": "full", "created_at": now,
            "timestamp": time.format("%Y-%m-%d %H:%M:%S%.6f").to_string(),
            "_timestamp": &now[..19], "inserted_at": now,
        });
        rows += &format!("{row}\n");
    }
    old.insert("sharded_events", rows).await;
    answer
}

/// The fixtures as an old instance that answers over HTTP. Returns its address.
async fn old_server(
    fixture: &common::Fixture,
    store: PathBuf,
    copy: Option<String>,
    listen: &str,
    trouble: Arc<Trouble>,
) -> String {
    std::fs::create_dir_all(store.join("posthog/session_recordings/30d")).unwrap();
    let old = StandIn {
        store,
        copy,
        trouble,
        postgres: fixture.postgres.clone(),
        clickhouse: fixture.get("MIGRATE_SOURCE_CLICKHOUSE_URL").to_owned(),
        database: fixture.name.clone(),
    };
    let app = Router::new()
        .route("/_preflight/", get(async || Json(json!({"django": true}))))
        .route("/_health", get(async || "ok"))
        .route("/batch/", post(take))
        .route("/e/", post(take))
        .route("/s/", post(take_recording))
        .route(
            "/api/environments/{team}/query/",
            post(async || Json(json!({"results": []}))),
        )
        .route(
            "/flags/",
            post(async || Json(json!({"flags": {}, "errorsWhileComputingFlags": false}))),
        )
        .with_state(old);
    let listener = TcpListener::bind(listen).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // The key of this test, which our server must know after the copy.
    let key = "UPDATE posthog_personalapikey SET scopes = '{*}', scoped_teams = NULL, \
               scoped_organizations = NULL, secure_value = \
               'sha256$' || encode(sha256('phx_made_up'), 'hex') WHERE id = 'key-sha256'";
    fixture.sql(key).await;
    let record = "UPDATE posthog_team SET session_recording_opt_in = true";
    fixture.sql(record).await;
    url
}

/// The old instance alone, for whoever follows docs/move-runbook.md: deploy/test/move.sh.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "runs until it is killed"]
async fn stand_in() {
    let fixture = common::Fixture::real("runbook").await;
    let store = tempfile::tempdir().unwrap();
    let copy = std::env::var("STAND_IN_STORE").ok();
    let listen = std::env::var("STAND_IN_LISTEN").unwrap();
    old_server(
        &fixture,
        store.path().to_owned(),
        copy,
        &listen,
        Arc::default(),
    )
    .await;
    println!("STAND-IN READY");
    std::future::pending::<()>().await;
}

/// The fixtures and the stand-in, before the first step.
async fn made_up(name: &str) -> (World, Arc<Trouble>, impl Sized) {
    let fixture = common::Fixture::real(name).await;
    let store = tempfile::tempdir().unwrap();
    let trouble = Arc::new(Trouble::default());
    let path = store.path().to_owned();
    let url = old_server(&fixture, path, None, "127.0.0.1:0", trouble.clone()).await;

    let mut source = fixture.environment.clone();
    source.retain(|(name, _)| name.starts_with("MIGRATE_SOURCE_"));
    source.push(("MIGRATE_SOURCE_API_KEY".into(), "phx_made_up".into()));
    for (name, value) in [
        ("NAME", "third".to_owned()),
        ("ENDPOINT", format!("file://{}", store.path().display())),
    ] {
        source.push((format!("MIGRATE_SOURCE_STORE_3_{name}"), value));
    }
    let token = "phc_FixtureProjectTokenOne".to_owned();
    let world = World::open(false, name, source, (url, token)).await;
    (world, trouble, (store, fixture))
}

#[tokio::test(flavor = "multi_thread")]
async fn dry_run() {
    let (world, _, _store) = made_up(NAME).await;
    for step in STEPS {
        world.step(step).await;
    }
    let asked = world.saved()["ask"].to_string();
    assert!(!asked.contains("fail here"), "{asked}");

    // Everything is done, so nothing is done again.
    let before = world.saved();
    world.step("copy").await;
    assert_eq!(world.saved(), before);
}
