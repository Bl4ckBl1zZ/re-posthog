//! Cohorts at full size. Run it with `tools/test/cohort-speed`.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::ids::{ProjectId, TeamId};
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams, RecordedJobs};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

/// The team of `insight-speed`, with its first 500,000 persons.
const TEAM: i64 = 900_001;
const PERSONS: i64 = 1_000_000;
/// New events go to another team, so that they can be removed.
const OTHER: i64 = 900_002;

struct World {
    context: Context,
    app: Router,
    jobs: RecordedJobs,
}

async fn world() -> World {
    let context = testing::context();
    testing::seed(&context).await;
    let team = Team {
        project_id: ProjectId(TEAM),
        ..testing::team(TEAM)
    };
    for statement in [
        "INSERT INTO projects (id, organization_id, name)
         VALUES ($1, '00000000-0000-0000-0000-000000000001', 'Speed') ON CONFLICT DO NOTHING",
        "INSERT INTO teams (id, project_id, name, api_token)
         VALUES ($1, $1, 'Speed', 'phc_test_900001') ON CONFLICT DO NOTHING",
    ] {
        let statement = sqlx::query(statement).bind(TEAM);
        statement.execute(&context.postgres).await.unwrap();
    }
    let mut context = testing::context_with(vec![team.clone()]);
    let teams = FakeTeams(vec![Arc::new(team)]);
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    let jobs = RecordedJobs::default();
    context.jobs = Arc::new(jobs.clone());
    context.query = Arc::new(Engine::new(
        context.postgres.clone(),
        Database::of(&context),
        context.teams.clone(),
        context.persons.clone(),
        1_000_000,
    ));
    let app = app_cohorts::routes().merge(app_flags::routes());
    let app = app.split_for_parts().0.with_state(context.clone());
    World { context, app, jobs }
}

impl World {
    async fn send(&self, method: &str, path: &str, body: Value) -> Value {
        let request = Request::builder().method(method).uri(path);
        let request = request.header("authorization", format!("Test {TEAM}"));
        let request = request.header("content-type", "application/json");
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(
            status.is_success(),
            "{path}: {}",
            String::from_utf8_lossy(&body)
        );
        serde_json::from_slice(&body).unwrap_or_default()
    }

    async fn cohort(&self, name: &str, values: Value) -> i64 {
        let filters = json!({"properties": {"type": "AND", "values": values}});
        let path = format!("/api/projects/{TEAM}/cohorts/");
        let made = self.send("POST", &path, json!({"name": name, "filters": filters}));
        made.await["id"].as_i64().unwrap()
    }

    async fn calculate(&self, cohort: i64) -> Duration {
        let jobs = app_cohorts::jobs();
        let job = jobs.iter().find(|job| job.kind() == "cohort_calculate");
        let payload = json!({"cohort": cohort, "team": TEAM});
        let start = Instant::now();
        let stop = CancellationToken::new();
        job.unwrap()
            .run(&self.context, payload, stop)
            .await
            .unwrap();
        start.elapsed()
    }

    async fn ask(&self, query: Value) -> Result<Duration, String> {
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        let start = Instant::now();
        match self.context.query.run(TeamId(TEAM), request).await {
            Ok(_) => Ok(start.elapsed()),
            Err(error) => Err(format!("{error:?}")),
        }
    }
}

const PERSON: &str = "'00000000-0000-4000-8000-' || lpad(to_hex(n), 12, '0')";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn fill() {
    let world = world().await;
    let start = Instant::now();
    for from in (0..PERSONS).step_by(100_000) {
        let persons = format!(
            "WITH made AS (INSERT INTO persons (team_id, uuid, properties, is_identified, created_at)
                 SELECT {TEAM}, ({PERSON})::uuid, jsonb_build_object('email', 'user-' || n || '@example.com',
                     'plan', ('{{free,free,free,pro,team}}'::text[])[1 + n % 5]), true, now() - interval '100 days'
                 FROM generate_series({from}::bigint, {from} + 99999) n RETURNING id, uuid)
             INSERT INTO person_distinct_ids (team_id, distinct_id, person_id)
             SELECT {TEAM}, 'user-' || ('x' || right(uuid::text, 12))::bit(48)::bigint, id FROM made"
        );
        let persons = sqlx::raw_sql(sqlx::AssertSqlSafe(persons));
        persons.execute(&world.context.postgres).await.unwrap();
    }
    println!("persons in Postgres after {:?}", start.elapsed());
    let more = "INSERT INTO persons SELECT {team:Int64}, toUUID(concat('00000000-0000-4000-8000-', \
        leftPad(lower(hex(number)), 12, '0'))), concat('{\"email\":\"user-', toString(number), '@example.com\",\"plan\":\"', \
        ['free','free','free','pro','team'][1 + number % 5], '\"}'), true, now64(3) - 8640000, 2, 0 FROM numbers(500000, 500000)";
    let more = world.context.clickhouse.statement(more);
    more.param("team", TEAM).execute().await.unwrap();
    // One static cohort with half of all persons, the way a file comes in.
    let csv: String = (0..500_000).map(|n| format!("user-{}\n", n * 2)).collect();
    let start = Instant::now();
    let path = format!("/api/projects/{TEAM}/cohorts/");
    let body = json!({"name": "Static half", "is_static": true, "csv": csv});
    let made = world.send("POST", &path, body).await;
    println!("a list of 500,000 ids took {:?}", start.elapsed());
    assert_eq!(made["last_import_unmatched_count"], 0);
}

fn did(kind: &str, event: &str, more: Value) -> Value {
    let mut criterion = json!({"type": "behavioral", "key": event, "event_type": "events",
        "value": kind, "time_value": 30, "time_interval": "day"});
    let all = criterion.as_object_mut().unwrap();
    all.extend(more.as_object().unwrap().clone());
    criterion
}

/// 49 cohorts, as different as those of a large project.
fn cohorts() -> Vec<(String, Value)> {
    let plan =
        |plan: &str| json!({"type": "person", "key": "plan", "operator": "exact", "value": [plan]});
    let mut all = vec![
        ("plan free (600,000)".to_owned(), json!([plan("free")])),
        (
            "not free".to_owned(),
            json!([{"type": "person", "key": "plan", "operator": "is_not", "value": ["free"]}]),
        ),
        (
            "mail contains 77".to_owned(),
            json!([{"type": "person", "key": "email", "operator": "icontains", "value": "77"}]),
        ),
    ];
    let week = json!({"seq_time_value": 7, "seq_time_interval": "day"});
    let price = json!([{"key": "price", "type": "event", "operator": "gt", "value": 50}]);
    let kinds = [
        (
            "did view, 30 days",
            did("performed_event", "$pageview", json!({})),
        ),
        (
            "did not view, 30 days",
            did("performed_event", "$pageview", json!({"negation": true})),
        ),
        (
            "did view, 180 days",
            did("performed_event", "$pageview", json!({"time_value": 180})),
        ),
        (
            "bought, 90 days",
            did("performed_event", "purchase", json!({"time_value": 90})),
        ),
        (
            "bought for more than 50",
            did(
                "performed_event",
                "purchase",
                json!({"event_filters": price}),
            ),
        ),
        (
            "viewed 10 times",
            did(
                "performed_event_multiple",
                "$pageview",
                json!({"operator": "gte", "operator_value": 10}),
            ),
        ),
        (
            "viewed first in a month",
            did("performed_event_first_time", "$pageview", json!({})),
        ),
        (
            "signed up, then bought",
            did(
                "performed_event_sequence",
                "signed up",
                json!({"seq_event": "purchase", "seq_event_type": "events", "seq_time_value": 7, "seq_time_interval": "day"}),
            ),
        ),
        (
            "stopped to view",
            did("stopped_performing_event", "$pageview", week.clone()),
        ),
        (
            "views again",
            did("restarted_performing_event", "$pageview", week),
        ),
        (
            "views every week",
            did(
                "performed_event_regularly",
                "$pageview",
                json!({"operator": "gte",
            "operator_value": 1, "time_value": 7, "min_periods": 3, "total_periods": 4}),
            ),
        ),
    ];
    for (name, criterion) in &kinds {
        all.push(((*name).to_owned(), json!([criterion])));
    }
    for (index, (name, criterion)) in kinds.iter().cycle().take(35).enumerate() {
        let plan = plan(["pro", "team", "free"][index % 3]);
        all.push((
            format!("{name} and a plan, {index}"),
            json!([plan, criterion]),
        ));
    }
    all
}

#[derive(Deserialize)]
struct Cost {
    memory: u64,
    ms: u64,
    rows: u64,
}

async fn cost(context: &Context, since: &str) -> Cost {
    let flush = context.clickhouse.statement("SYSTEM FLUSH LOGS query_log");
    flush.execute().await.unwrap();
    let cost = context.clickhouse.statement(
        "SELECT toUInt64(max(memory_usage)) AS memory, toUInt64(max(query_duration_ms)) AS ms, \
             toUInt64(max(read_rows)) AS rows FROM system.query_log \
         WHERE event_date >= today() - 1 AND type != 'QueryStart' AND query LIKE '%FORMAT JSONCompactEachRow%' \
             AND event_time_microseconds >= {since:DateTime64(6, 'UTC')} \
         SETTINGS output_format_json_quote_64bit_integers = 0",
    );
    let cost = cost.param("since", since).rows::<Cost>().await.unwrap();
    cost.into_iter().next().unwrap()
}

fn now() -> String {
    chrono::Utc::now()
        .format("%Y-%m-%d %H:%M:%S%.6f")
        .to_string()
}

fn show(name: &str, mut times: Vec<Duration>) -> Duration {
    times.sort_unstable();
    let at = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
    println!(
        "  {name:<34}{:>6}  p50 {:>7} ms  p95 {:>7} ms  most {:>7} ms",
        times.len(),
        at(0.5).as_millis(),
        at(0.95).as_millis(),
        at(1.0).as_millis()
    );
    at(0.95)
}

/// What people and apps notice for a while: insights one after the other, flags and new
/// events all the time.
async fn phase(world: &Arc<World>, name: &str, half: i64, most: Duration, busy: &AtomicBool) {
    println!("{name}");
    let stop = CancellationToken::new();
    let intake = tokio::spawn({
        let (world, stop) = (world.clone(), stop.clone());
        async move {
            let mut times = vec![];
            let mut clock = tokio::time::interval(Duration::from_secs(1));
            while !stop.is_cancelled() {
                clock.tick().await;
                let now = now();
                let rows: String = (0..100)
                    .map(|n| {
                        json!({"team_id": OTHER, "uuid": Uuid::now_v7(), "event": "$pageview",
                            "distinct_id": format!("user-{n}"), "timestamp": now, "created_at": now,
                            "person_id": format!("00000000-0000-4000-8000-{n:012x}"), "person_mode": "full",
                            "properties": "{\"$browser\":\"Chrome\"}", "version": 1})
                        .to_string()
                            + "\n"
                    })
                    .collect();
                let insert = "INSERT INTO events FORMAT JSONEachRow";
                let insert = world.context.clickhouse.statement(insert);
                let start = Instant::now();
                insert.insert(rows.into(), None).await.unwrap();
                times.push(start.elapsed());
            }
            times
        }
    });
    let flags = tokio::spawn({
        let (world, stop) = (world.clone(), stop.clone());
        async move {
            let mut times = vec![];
            let mut n = 0_u64;
            while !stop.is_cancelled() {
                n = (n * 48_271 + 11) % 1_000_000;
                let body = json!({"token": format!("phc_test_{TEAM}"), "distinct_id": format!("user-{n}")});
                let start = Instant::now();
                let answer = world.send("POST", "/flags/?v=2", body).await;
                times.push(start.elapsed());
                assert_eq!(
                    answer["flags"]["half"]["enabled"],
                    n.is_multiple_of(2),
                    "user-{n}: {answer}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            times
        }
    });
    let trends = |days: i64, properties: Value| {
        json!({"kind": "TrendsQuery", "dateRange": {"date_from": format!("-{days}d")}, "properties": properties,
            "series": [{"kind": "EventsNode", "event": "$pageview", "math": "dau"}]})
    };
    let filter = json!([{"type": "cohort", "key": "id", "value": half, "operator": "in"}]);
    let funnel = json!({"kind": "FunnelsQuery", "dateRange": {"date_from": "-30d"},
        "series": [{"kind": "EventsNode", "event": "signed up"}, {"kind": "EventsNode", "event": "purchase"}]});
    let kinds = [
        ("trend, 7 days", trends(7, json!([]))),
        ("trend, 7 days, cohort", trends(7, filter.clone())),
        ("trend, 30 days", trends(30, json!([]))),
        ("trend, 30 days, cohort", trends(30, filter)),
        ("funnel, 30 days", funnel),
    ];
    let mut times: BTreeMap<&str, Vec<Duration>> = BTreeMap::new();
    let start = Instant::now();
    while start.elapsed() < most && busy.load(Ordering::Relaxed) {
        for (name, query) in &kinds {
            match world.ask(query.clone()).await {
                Ok(time) => times.entry(name).or_default().push(time),
                Err(error) => println!("  {name} FAILED: {error}"),
            }
        }
    }
    stop.cancel();
    for (name, times) in times {
        show(name, times);
    }
    show("flags", flags.await.unwrap());
    show("insert of 100 events", intake.await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn measure() {
    let world = Arc::new(world().await);
    let postgres = &world.context.postgres;
    let half: i64 = sqlx::query_scalar(
        "SELECT id FROM cohorts WHERE project_id = $1 AND is_static ORDER BY id LIMIT 1",
    )
    .bind(TEAM)
    .fetch_one(postgres)
    .await
    .unwrap();
    println!(
        "static cohort of 500,000: {:?}, and again {:?}",
        world.calculate(half).await,
        world.calculate(half).await
    );
    let property = json!({"key": "id", "type": "cohort", "operator": "in", "value": half});
    let path = format!("/api/projects/{TEAM}/feature_flags/");
    let filters = json!({"groups": [{"properties": [property], "rollout_percentage": 100}]});
    let known: Option<i64> =
        sqlx::query_scalar("SELECT id FROM feature_flags WHERE team_id = $1 LIMIT 1")
            .bind(TEAM)
            .fetch_optional(postgres)
            .await
            .unwrap();
    if known.is_none() {
        world
            .send("POST", &path, json!({"key": "half", "filters": filters}))
            .await;
    }

    let mut ids = vec![half];
    println!(
        "{:<44}{:>9}{:>9}{:>8}{:>14}{:>10}",
        "cohort", "all ms", "query ms", "MB", "rows", "members"
    );
    let mut total = Duration::ZERO;
    let mut slowest = vec![];
    let started = Instant::now();
    for (index, (name, values)) in cohorts().into_iter().enumerate() {
        if index >= 14 && started.elapsed() > Duration::from_secs(100) {
            break;
        }
        let id = world.cohort(&name, values).await;
        ids.push(id);
        let since = now();
        let time = world.calculate(id).await;
        slowest.push((time, id));
        total += time;
        let path = format!("/api/projects/{TEAM}/cohorts/{id}/");
        let cohort = world.send("GET", &path, Value::Null).await;
        let cost = cost(&world.context, &since).await;
        if index < 14 || cohort["count"].is_null() || time > Duration::from_secs(20) {
            println!(
                "{name:<44}{:>9}{:>9}{:>8}{:>14}{:>10}  {}",
                time.as_millis(),
                cost.ms,
                cost.memory / 1_000_000,
                cost.rows,
                cohort["count"],
                cohort["last_error_message"].as_str().unwrap_or("")
            );
        }
    }
    println!("these {} once: {total:?}", ids.len() - 1);
    world.jobs.0.lock().unwrap().clear();

    let always = AtomicBool::new(true);
    phase(
        &world,
        "nothing else runs",
        half,
        Duration::from_secs(25),
        &always,
    )
    .await;
    let busy = Arc::new(AtomicBool::new(true));
    let all = tokio::spawn({
        let (world, busy) = (world.clone(), busy.clone());
        async move {
            let start = Instant::now();
            let mut done = vec![];
            slowest.sort_unstable_by(|a, b| b.cmp(a));
            for (_, id) in slowest {
                if start.elapsed() > Duration::from_secs(150) {
                    break;
                }
                done.push(world.calculate(id).await.as_millis());
                // A failure is shown at the cohort, and no error of the job.
                let path = format!("/api/projects/{TEAM}/cohorts/{id}/");
                let cohort = world.send("GET", &path, Value::Null).await;
                let error = &cohort["last_error_message"];
                assert!(error.is_null(), "{error}");
            }
            busy.store(false, Ordering::Relaxed);
            (done, start.elapsed())
        }
    });
    let name = "cohorts are calculated without a pause";
    phase(&world, name, half, Duration::from_secs(200), &busy).await;
    println!("  each calculated in ms, and all: {:?}", all.await.unwrap());
}

/// Leaves the tables as they were: the rows of the other tests have version 1.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "slow"]
async fn clean_up() {
    let world = world().await;
    for statement in [
        "DELETE FROM persons WHERE team_id = {team:Int64} AND version = 2",
        "DELETE FROM cohort_members WHERE team_id = {team:Int64}",
        "DELETE FROM events WHERE team_id = {other:Int64}",
        "OPTIMIZE TABLE persons FINAL",
    ] {
        let statement = world.context.clickhouse.statement(statement);
        let statement = statement.param("team", TEAM).param("other", OTHER);
        let statement = statement.timeout(Duration::from_secs(120));
        statement.execute().await.unwrap();
    }
    println!("removed all rows of this test");
}
