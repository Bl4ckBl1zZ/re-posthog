//! A migration from a real PostHog, filled with made-up data: events are taken here and
//! sent on to it, some go to it directly, and then its history is copied and compared.
//!
//! Needs the reference (`tools/test/reference`) and the lane's databases:
//!   reference run --set rehearsal --fresh -- <this test> --ignored
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use app_core::clickhouse::{self, ClickHouse};
use app_core::config::{Config, Hidden};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const NAME: &str = "rehearsal";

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

async fn until(what: &str, seconds: u64, mut check: impl AsyncFnMut() -> bool) {
    for _ in 0..seconds {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("{what} did not happen");
}

async fn send(url: &str, token: &str, events: &[Value]) {
    let request = Client::new().post(format!("{url}/batch/"));
    let request = request.json(&json!({"api_key": token, "batch": events}));
    let answer = request.send().await.unwrap();
    assert_eq!(answer.status(), 200, "{}", answer.text().await.unwrap());
}

async fn record(url: &str, token: &str, session: &str, start: i64, events: usize) {
    let snapshot: Vec<Value> = (0..events)
        .map(|n| {
            json!({"type": 3, "timestamp": start + i64::try_from(n).unwrap() * 100,
                "data": {"source": 2, "type": 2, "id": 6, "x": n, "y": 5}})
        })
        .collect();
    let body = json!([{"event": "$snapshot", "uuid": Uuid::now_v7(), "properties": {
        "token": token, "distinct_id": "ann", "$session_id": session, "$window_id": session,
        "$snapshot_source": "web", "$snapshot_bytes": 1000, "$snapshot_data": snapshot}}]);
    let request = Client::new().post(format!("{url}/s/")).json(&body);
    assert_eq!(request.send().await.unwrap().status(), 200);
}

fn event(name: &str, person: &str, properties: Value) -> Value {
    json!({"event": name, "distinct_id": person, "uuid": Uuid::now_v7(),
        "timestamp": chrono::Utc::now().to_rfc3339(), "properties": properties})
}

#[derive(Deserialize)]
struct Count {
    count: u64,
}

async fn count(client: &ClickHouse, sql: &str) -> u64 {
    client.statement(sql).rows::<Count>().await.unwrap()[0].count
}

async fn migrate(environment: &[(String, String)], args: &[&str]) -> (u8, Value) {
    let mut out = Vec::new();
    let args = args.iter().map(|&arg| arg.to_owned()).collect();
    let say: app_migrate::cli::Say = Arc::new(|text| println!("{text}"));
    let cancel = CancellationToken::new();
    let environment = environment.to_vec();
    let code = app_migrate::cli::run(args, environment, &mut out, say, cancel).await;
    let report: Value = serde_json::from_slice(&out).unwrap_or_default();
    for finding in report["findings"].as_array().into_iter().flatten() {
        println!(
            "{} {} [{}] {} ({})",
            finding["severity"],
            finding["entity"],
            finding["item"],
            finding["reason"],
            finding["count"]
        );
    }
    println!("{:#}", report["sections"][0]["tables"]);
    (code, report)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a PostHog"]
async fn a_real_posthog_is_mirrored_copied_and_compared() {
    let file = std::env::var("REFERENCE_CREDENTIALS").unwrap();
    let old: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let of = |name: &str| old[name].as_str().unwrap().to_owned();
    let get = |name: &str| std::env::var(name).unwrap();
    let (old_url, token) = (of("base_url"), of("token"));
    let team = old["project_id"].as_i64().unwrap();

    // The source keeps what earlier runs have sent.
    let run = Uuid::now_v7().simple().to_string();
    let marker = format!("rehearsal-{run}");
    let traces = [format!("before-{run}"), format!("after-{run}")];

    // Databases of our own on the lane's servers.
    let admin = client(
        &get("CLICKHOUSE_URL"),
        &get("CLICKHOUSE_DATABASE"),
        &get("CLICKHOUSE_USER"),
        &get("CLICKHOUSE_PASSWORD"),
    );
    for sql in [
        format!("DROP DATABASE IF EXISTS {NAME} SYNC"),
        format!("CREATE DATABASE {NAME}"),
    ] {
        admin.statement(sql).execute().await.unwrap();
    }
    let ours = client(
        &get("CLICKHOUSE_URL"),
        NAME,
        &get("CLICKHOUSE_USER"),
        &get("CLICKHOUSE_PASSWORD"),
    );
    let base = get("DATABASE_URL");
    let lane = sqlx::PgPool::connect(&base).await.unwrap();
    let sql = format!("DROP SCHEMA IF EXISTS {NAME} CASCADE; CREATE SCHEMA {NAME}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&lane)
        .await
        .unwrap();
    let database = format!("{base}?options=-csearch_path%3D{NAME}");
    let postgres = sqlx::PgPool::connect(&database).await.unwrap();
    app_core::schema::migrate_postgres(&postgres).await.unwrap();
    let sql = "INSERT INTO organizations (id, name, slug) VALUES ($1, 'Test', 'test')";
    sqlx::query(sql)
        .bind(Uuid::nil())
        .execute(&postgres)
        .await
        .unwrap();
    let sql = "INSERT INTO projects (id, organization_id, name) VALUES ($1, $2, 'Test')";
    let insert = sqlx::query(sql).bind(team).bind(Uuid::nil());
    insert.execute(&postgres).await.unwrap();
    let sql = "INSERT INTO teams (id, project_id, name, api_token, replay_enabled) \
               VALUES ($1, $1, 'Test', $2, true)";
    let insert = sqlx::query(sql).bind(team).bind(&token);
    insert.execute(&postgres).await.unwrap();

    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut environment: Vec<(String, String)> = [
        ("PUBLIC_URL", url.clone()),
        ("DATA_DIR", data.path().to_str().unwrap().to_owned()),
        (
            "SECRET_KEY",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
        ),
        ("DATABASE_URL", database),
        ("CLICKHOUSE_URL", get("CLICKHOUSE_URL")),
        ("CLICKHOUSE_USER", get("CLICKHOUSE_USER")),
        ("CLICKHOUSE_PASSWORD", get("CLICKHOUSE_PASSWORD")),
        ("CLICKHOUSE_DATABASE", NAME.into()),
        ("MIRROR_URL", old_url.clone()),
        ("MIRROR_MARKER", marker.clone()),
    ]
    .map(|(name, value)| (name.to_owned(), value))
    .to_vec();
    let settings: BTreeMap<String, String> = environment.iter().cloned().collect();
    let config = Config::read(|name| settings.get(name).cloned()).unwrap();
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    until("ready", 60, async || {
        let answer = Client::new().get(format!("{url}/_ready")).send().await;
        answer.is_ok_and(|answer| answer.status().is_success())
    })
    .await;

    // A recording that starts before the switch, there only.
    let now = chrono::Utc::now().timestamp_millis();
    let session = Uuid::now_v7().to_string();
    record(&old_url, &token, &session, now - 60_000, 10).await;
    let mut there = vec![event(&format!("direct {run}"), "bob", json!({"n": 1}))];
    there.push(event(
        &format!("direct {run} 🦔"),
        "bob",
        json!({"$set": {"plan": "pro"}}),
    ));
    // The old instance keeps its texts and the picture in places of their own.
    let picture = format!("data:image/png;base64,{}", "iVBORw0KGgoAAAAN".repeat(8000));
    let ai = |trace: &str| {
        json!({"$ai_trace_id": trace, "$ai_model": "example-model",
            "$ai_input": [{"role": "user", "content": [{"type": "text", "text": "Hëllo 🦔"},
                {"type": "image_url", "image_url": {"url": picture}}]}],
            "$ai_output_choices": [{"role": "assistant", "content": "An answer"}]})
    };
    there.push(event("$ai_generation", "bob", ai(&traces[0])));
    send(&old_url, &token, &there).await;

    // After it.
    let mut here = Vec::new();
    for n in 0..200 {
        let person = format!("person-{}", n % 7);
        let properties = json!({"n": n, "$ip": "203.0.113.9", "$browser": "Firefox"});
        here.push(event(
            ["opened", "clicked", "ünï 🦔"][n % 3],
            &person,
            properties,
        ));
    }
    here.push(event(
        "$identify",
        "ann@example.com",
        json!({"$anon_distinct_id": "person-1"}),
    ));
    here.push(event(
        "long",
        "ann@example.com",
        json!({"text": "x".repeat(100_000)}),
    ));
    here.push(event(&"🦔".repeat(150), "person-2", json!({})));
    here.push(event(
        "private",
        "person-x",
        json!({"$process_person_profile": false}),
    ));
    here.push(event("$ai_generation", "person-2", ai(&traces[1])));
    for part in here.chunks(50) {
        send(&url, &token, part).await;
    }
    record(&url, &token, &session, now, 20).await;

    let source = client(
        &of("clickhouse_url"),
        &of("clickhouse_database"),
        "default",
        "",
    );
    let mirrored = format!(
        "SELECT uniqExact(uuid) AS count FROM events \
         WHERE JSONExtractString(properties, '$mirrored_by') = '{marker}' \
         AND NOT startsWith(event, '$ai_')"
    );
    let wanted = here.len() as u64;
    until("the mirrored events", 180, async || {
        count(&source, &mirrored).await == wanted - 1
    })
    .await;
    let direct =
        format!("SELECT count() AS count FROM events WHERE startsWith(event, 'direct {run}')");
    until("the direct events", 60, async || {
        count(&source, &direct).await == 2
    })
    .await;
    let texts = format!(
        "SELECT count() AS count FROM ai_events \
         WHERE trace_id IN ('{}', '{}') AND input != ''",
        traces[0], traces[1]
    );
    // A service of its own stores them, which a small PostHog can lack.
    let mut has_ai = false;
    for _ in 0..180 {
        has_ai = count(&source, &texts).await == 2;
        if has_ai {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    if !has_ai {
        println!("NOT CHECKED: this PostHog has not stored the AI events");
    }
    let blocks = format!(
        "SELECT toUInt64(sum(event_count)) AS count FROM session_replay_events \
         WHERE session_id = '{session}'"
    );
    until("the mirrored recording", 180, async || {
        count(&source, &blocks).await >= 30
    })
    .await;
    let live = "SELECT count() AS count FROM events FINAL WHERE version > 0";
    let own = "SELECT toUInt64(sum(event_count)) AS count FROM replay_blocks FINAL";
    until("our recording", 120, async || count(&ours, own).await == 20).await;
    until("our events", 60, async || {
        count(&ours, live).await == wanted
    })
    .await;

    for (name, value) in [
        ("MIGRATE_SOURCE_POSTGRES_URL", of("postgres_url")),
        ("MIGRATE_SOURCE_CLICKHOUSE_URL", of("clickhouse_url")),
        ("MIGRATE_SOURCE_CLICKHOUSE_USER", "default".into()),
        (
            "MIGRATE_SOURCE_CLICKHOUSE_DATABASE",
            of("clickhouse_database"),
        ),
        ("MIGRATE_SOURCE_STORE_1_NAME", "seaweedfs".into()),
        ("MIGRATE_SOURCE_STORE_1_ENDPOINT", of("s3_endpoint")),
        ("MIGRATE_SOURCE_STORE_1_ACCESS_KEY", of("s3_access_key_id")),
        (
            "MIGRATE_SOURCE_STORE_1_SECRET_KEY",
            of("s3_secret_access_key"),
        ),
        ("MIGRATE_MAX_LOAD", "1000".into()),
        ("MIGRATE_MAX_MERGES", "1000".into()),
        ("MIGRATE_MIN_FREE_MEMORY_MB", "1".into()),
    ] {
        environment.push((name.into(), value));
    }
    let (code, _) = migrate(&environment, &["copy", "--events", "--format", "json"]).await;
    assert!(matches!(code, 0 | 3), "events: {code}");
    let (code, _) = migrate(&environment, &["verify", "--events", "--format", "json"]).await;
    assert!(matches!(code, 0 | 3), "verify: {code}");
    let copy_recordings = ["copy", "--recordings", "--format", "json"];
    let (code, report) = migrate(&environment, &copy_recordings).await;
    assert!(matches!(code, 0 | 3), "recordings: {code}");
    // Those that PostHog has stored only now, and we do not have at all.
    let left_out = report["findings"].as_array().unwrap().iter();
    let left_out = left_out
        .filter(|finding| finding["reason"].as_str().unwrap().contains("too recent"))
        .map(|finding| finding["count"].as_u64().unwrap())
        .sum::<u64>();

    // Every event once, whichever way it came.
    #[derive(Deserialize)]
    struct Id {
        uuid: Uuid,
    }
    let ids = async |client: &ClickHouse, sql: &str| -> Vec<Uuid> {
        let rows = client.statement(sql).rows::<Id>().await.unwrap();
        rows.into_iter().map(|row| row.uuid).collect()
    };
    let without = if has_ai {
        ""
    } else {
        "WHERE NOT startsWith(event, '$ai_')"
    };
    let at_source = ids(
        &source,
        &format!("SELECT DISTINCT uuid FROM events {without}"),
    )
    .await;
    let at_target = ids(&ours, &format!("SELECT uuid FROM events FINAL {without}")).await;
    assert_eq!(at_target.len(), at_source.len());
    let set = |ids: Vec<Uuid>| ids.into_iter().collect::<BTreeSet<_>>();
    assert_eq!(set(at_target), set(at_source));

    // Both AI events have their texts and the picture.
    #[derive(Deserialize)]
    struct Texts {
        input: String,
        output: String,
    }
    for trace in traces.iter().filter(|_| has_ai) {
        let sql = "SELECT JSONExtractRaw(properties, '$ai_input') AS input, \
                   JSONExtractRaw(properties, '$ai_output_choices') AS output FROM events FINAL \
                   WHERE JSONExtractString(properties, '$ai_trace_id') = {trace:String}";
        let rows = ours.statement(sql).param("trace", trace);
        let row = rows.rows::<Texts>().await.unwrap().pop().unwrap();
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let want = ai(trace);
        assert_eq!(read(&row.input), want["$ai_input"], "{trace}");
        assert_eq!(read(&row.output), want["$ai_output_choices"], "{trace}");
    }

    // Every recording is complete, and nothing in it is doubled.
    #[derive(Deserialize)]
    struct Recording {
        session_id: String,
        events: u64,
    }
    let recordings = async |client: &ClickHouse, sql: &str| -> BTreeMap<String, u64> {
        let rows = client.statement(sql).rows::<Recording>().await.unwrap();
        rows.into_iter()
            .map(|row| (row.session_id, row.events))
            .collect()
    };
    let there = recordings(
        &source,
        "SELECT session_id, toUInt64(sum(event_count)) AS events \
         FROM session_replay_events GROUP BY session_id",
    )
    .await;
    let of_ours = "SELECT session_id, toUInt64(sum(event_count)) AS events \
                   FROM replay_blocks FINAL WHERE is_deleted = 0 GROUP BY session_id";
    let copied = recordings(&ours, of_ours).await;
    assert_eq!(copied[&session], 30);
    assert_eq!(copied.len() as u64 + left_out, there.len() as u64);
    // Our own part is stored, so there is nothing to wait for.
    environment.push(("MIGRATE_RECENT_MINUTES".into(), "0".into()));
    let (code, _) = migrate(&environment, &copy_recordings).await;
    assert!(matches!(code, 0 | 3), "recordings again: {code}");
    assert_eq!(recordings(&ours, of_ours).await, there);
    let verify = ["verify", "--recordings", "--format", "json"];
    let (code, _) = migrate(&environment, &verify).await;
    assert!(matches!(code, 0 | 3), "verify recordings: {code}");

    stop.cancel();
    server.await.unwrap().unwrap();
    admin
        .statement(format!("DROP DATABASE {NAME} SYNC"))
        .execute()
        .await
        .unwrap();
    let sql = format!("DROP SCHEMA {NAME} CASCADE");
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&lane)
        .await
        .unwrap();
}
