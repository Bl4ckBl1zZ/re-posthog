//! What could not be looked at is an open question, never "nothing found". Each test
//! hides something from `check` or changes it behind its back.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use app_migrate::config::Config;
use app_migrate::progress::{
    Finding, Fingerprint, MemoryProgress, Progress, Severity, TargetProgress, Unit, UnitId,
};
use app_migrate::source::paging::{EventCursor, EventPages, Keyset};
use app_migrate::source::{Gate, Source, SourceError};
use common::{Fixture, Run, clickhouse, findings};
use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

async fn connect(fixture: &Fixture) -> Source {
    let config = Config::load(fixture.environment.clone(), None, None).unwrap();
    let gate = Gate::new(config.limits.clone(), CancellationToken::new(), |_| {});
    Source::connect(&config, gate).await.unwrap()
}

/// Findings whose text has all of these parts.
fn matching(report: &Value, parts: &[&str]) -> Vec<String> {
    let mut list = findings(report);
    list.retain(|line| parts.iter().all(|part| line.contains(part)));
    list
}

#[track_caller]
fn expect(report: &Value, parts: &[&str]) {
    let found = matching(report, parts);
    let all = findings(report).join("\n");
    assert!(!found.is_empty(), "no finding with {parts:?} in\n{all}");
}

fn section<'a>(report: &'a Value, id: &str) -> &'a Value {
    let sections = report["sections"].as_array().unwrap();
    sections.iter().find(|section| section["id"] == id).unwrap()
}

fn unanswered(report: &Value, id: &str) -> String {
    section(report, id)["unanswered"].to_string()
}

fn fact(report: &Value, id: &str, name: &str) -> Value {
    let facts = section(report, id)["facts"].as_array().unwrap();
    let found = facts.iter().find(|fact| fact[0] == name);
    found.map_or(Value::Null, |fact| fact[1].clone())
}

fn environment_of(user: &str, grants: &str) -> String {
    format!(
        "CREATE USER OR REPLACE {user} IDENTIFIED BY '{}'; {grants}",
        common::PASSWORD
    )
}

/// Runs `check` while another session holds a table, from the moment `at` is said.
async fn check_locked(fixture: &Fixture, table: &str, at: &'static str) -> Run {
    let (want, wanted) = mpsc::channel::<()>();
    let (have, had) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel::<()>();
    let pool = fixture.postgres.clone();
    let sql = format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE");
    let handle = tokio::runtime::Handle::current();
    let holder = std::thread::spawn(move || {
        if wanted.recv().is_err() {
            return;
        }
        handle.block_on(async {
            let mut transaction = pool.begin().await.unwrap();
            let sql = sqlx::AssertSqlSafe(sql);
            sqlx::raw_sql(sql).execute(&mut *transaction).await.unwrap();
            have.send(()).unwrap();
            while finished.try_recv().is_err() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            transaction.rollback().await.unwrap();
        });
    });
    let (want, had) = (Mutex::new(want), Mutex::new(had));
    let args = ["check", "--fresh", "--format", "json"];
    let run = fixture.run_until(&args, move |line| {
        if line.contains(at) {
            want.lock().unwrap().send(()).unwrap();
            had.lock().unwrap().recv().unwrap();
        }
        false
    });
    let run = run.await;
    done.send(()).unwrap();
    tokio::task::spawn_blocking(move || holder.join().unwrap())
        .await
        .unwrap();
    run
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_table_is_not_an_empty_one() {
    let fixture = Fixture::new("locked").await;
    fixture
        .sql(
            "CREATE TABLE ee_explicitteammembership (id int); \
             INSERT INTO ee_explicitteammembership VALUES (1), (2), (3)",
        )
        .await;
    let rule = ["blocker access", "ee_explicitteammembership"];
    expect(&fixture.check().await, &[rule[0], rule[1], "(3)"]);

    let run = check_locked(&fixture, "ee_explicitteammembership", "Who may see").await;
    assert_eq!(run.code, 1, "{}", run.said);
    let report = run.report();
    let open = unanswered(&report, "access");
    assert!(open.contains("ee_explicitteammembership"), "{open}");
    expect(&report, &rule);

    let run = check_locked(&fixture, "posthog_person", "Persons, groups").await;
    assert_eq!(run.code, 1);
    let report = run.report();
    let open = unanswered(&report, "persons");
    assert!(open.contains("persons per environment"), "{open}");
    let rows = &section(&report, "persons")["tables"][0]["rows"];
    assert_eq!(rows[0][1], "not known", "{rows}");
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_only_two_seconds_for_a_lock() {
    let fixture = Fixture::new("lock_wait").await;
    let source = connect(&fixture).await;
    let mut holder = fixture.postgres.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE posthog_team IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let start = Instant::now();
    let query = source.postgres.query("SELECT count(*) FROM posthog_team");
    let error = query.scalar::<i64>().await.unwrap_err();
    // While we wait, everything of the source that comes after us waits too.
    let waited = start.elapsed();
    assert!(waited < Duration::from_secs(6), "{waited:?}");
    assert!(matches!(error, SourceError::Locked { .. }), "{error}");
    assert!(!error.is_limit(), "a lock says nothing about the size");
    holder.rollback().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn another_configuration_starts_from_the_beginning() {
    let mut fixture = Fixture::new("changed").await;
    let right = fixture.get("MIGRATE_SOURCE_FLAGS_SECRET_KEYS").to_owned();
    // As long as the right ones, so that only the value differs.
    let wrong = "x".repeat(right.len());
    fixture.set("MIGRATE_SOURCE_FLAGS_SECRET_KEYS", &wrong);
    let stop = |line: &str| line.contains("Cohorts and");
    assert_eq!(fixture.run_until(&["check"], stop).await.code, 5);
    fixture.set("MIGRATE_SOURCE_FLAGS_SECRET_KEYS", &right);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert!(!run.said.contains("going on"), "{}", run.said);
    let wrong_key = matching(
        &run.report(),
        &["posthog_featureflag.filters", "no given key"],
    );
    assert_eq!(wrong_key, Vec::<String>::new());

    // Another database, where only the name in the URL differs.
    let other = Fixture::new("chang_2").await;
    other
        .sql(
            "INSERT INTO ee_accesscontrol VALUES \
             (gen_random_uuid(), 1, 'feature_flag', '2', 'none', NULL, NULL)",
        )
        .await;
    assert_eq!(fixture.run_until(&["check"], stop).await.code, 5);
    let url = other.get("MIGRATE_SOURCE_POSTGRES_URL");
    fixture.set("MIGRATE_SOURCE_POSTGRES_URL", url);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert!(!run.said.contains("going on"), "{}", run.said);
    expect(&run.report(), &["blocker access", "feature_flag, none"]);

    // A limit changes no answer.
    assert_eq!(fixture.run_until(&["check"], stop).await.code, 5);
    fixture.set("MIGRATE_MAX_THREADS", "1");
    let run = fixture.run(&["check"]).await;
    assert!(run.said.contains("going on"), "{}", run.said);
}

#[tokio::test(flavor = "multi_thread")]
async fn old_answers_are_asked_again() {
    let fixture = Fixture::new("day_old").await;
    let stop = |line: &str| line.contains("Cohorts and");
    for (hours, goes_on) in [(23, true), (25, false)] {
        assert_eq!(fixture.run_until(&["check"], stop).await.code, 5);
        let changed = sqlx::query(
            "UPDATE migration_units SET cursor = jsonb_set(cursor, '{started_at}', \
             to_jsonb((cursor->>'started_at')::timestamptz - make_interval(hours => $1))) \
             WHERE unit = 'run'",
        )
        .bind(hours)
        .execute(&fixture.target)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        let run = fixture.run(&["check"]).await;
        assert_eq!(run.said.contains("going on"), goes_on, "{hours} hours");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn clickhouse_tables_that_the_login_may_not_see() {
    let mut fixture = Fixture::new("hidden").await;
    let name = fixture.name.clone();
    let tables = clickhouse(
        &name,
        "SELECT name FROM system.tables WHERE database = currentDatabase()",
    );
    clickhouse(
        &name,
        "CREATE TABLE logs34 (team_id Int32, timestamp DateTime64(6), observed_timestamp DateTime64(6)) \
         ENGINE = MergeTree ORDER BY team_id; \
         INSERT INTO logs34 SELECT 1, now64(), now64() FROM numbers(1000)",
    );
    let report = fixture.check().await;
    expect(&report, &["warning products [logs]", "(1000)"]);
    assert_eq!(unanswered(&report, "products"), "[]");

    let user = format!("{name}_ro");
    let grants: String = tables
        .lines()
        .map(|table| format!("GRANT SELECT ON {name}.`{table}` TO {user}; "))
        .collect();
    let system = format!("GRANT SELECT ON system.* TO {user}; ");
    clickhouse(
        &name,
        &environment_of(&user, &(system.clone() + grants.as_str())),
    );
    fixture.set("MIGRATE_SOURCE_CLICKHOUSE_USER", &user);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1);
    for id in ["schema", "products", "volumes"] {
        let open = unanswered(&run.report(), id);
        assert!(open.contains("may not see every table"), "{id}: {open}");
    }

    // The statement of the help is enough, also without the load of the machine.
    let help = fixture.run(&["--help"]).await.out;
    let grant = "GRANT SELECT ON posthog.* TO migrate;";
    assert!(help.contains(grant), "{help}");
    let grant = grant.replace("posthog", &name).replace("migrate", &user);
    let hidden = format!("REVOKE SELECT ON system.asynchronous_metrics FROM {user};");
    clickhouse(
        &name,
        &environment_of(&user, &(system + grant.as_str() + hidden.as_str())),
    );
    let run = fixture.run(&["check", "--format", "json"]).await;
    let report = run.report();
    assert_eq!(unanswered(&report, "products"), "[]");
    expect(
        &report,
        &["warning clickhouse [free memory]", "nothing pauses"],
    );
    let told = run.said.matches("does not tell its free memory").count();
    assert_eq!(told, 1, "{}", run.said);
}

/// Rows that the last page of events read.
fn rows_read(fixture: &Fixture) -> u64 {
    let read = clickhouse(
        &fixture.name,
        "SYSTEM FLUSH LOGS; SELECT read_rows FROM system.query_log WHERE type = 'QueryFinish' \
         AND log_comment = 'migrate (read only)' AND current_database = currentDatabase() \
         AND query LIKE '%__h1%' ORDER BY event_time_microseconds DESC LIMIT 1",
    );
    read.trim().parse().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_does_not_read_the_whole_day() {
    let fixture = Fixture::new("reads").await;
    // Many names on one day, and one name that fills the next day.
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         SELECT generateUUIDv4(), concat('e', toString(number % 50)), repeat('x', 100), \
         '2026-04-02 01:00:00', 1, toString(number), now() FROM numbers(400000); \
         INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         SELECT generateUUIDv4(), 'big', repeat('x', 100), \
         '2026-04-03 01:00:00', 1, toString(number), now() FROM numbers(400000)",
    );
    let source = connect(&fixture).await;
    for columns in [
        "uuid",
        "toString(uuid) AS uuid, toString(timestamp) AS timestamp",
    ] {
        for (day, event) in [("2026-04-02", "e25"), ("2026-04-03", "big")] {
            let pages = EventPages {
                table: "sharded_events".into(),
                columns: columns.into(),
                size: 1000,
            };
            let hex = event.bytes().map(|byte| format!("{byte:02X}"));
            let middle = EventCursor {
                event: hex.collect(),
                distinct_id_hash: u64::MAX / 2,
                uuid_hash: 0,
            };
            for cursor in [EventCursor::default(), middle] {
                let page = pages.page::<Value>(&source.clickhouse, 1, day, &cursor);
                assert!(page.await.unwrap().rows.len() > 900);
                tokio::time::sleep(Duration::from_millis(200)).await;
                let read = rows_read(&fixture);
                assert!(read < 60_000, "`{columns}` on {day}: {read} rows");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_with_a_value_that_is_not_text() {
    let fixture = Fixture::new("not_utf8").await;
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) VALUES \
         ('00000000-0000-7000-8000-000000000c01', 'one', '{\"a\": 1}', '2026-04-03 01:00:00', 1, 'good', now()), \
         ('00000000-0000-7000-8000-000000000c02', 'two', '{\"a\": 2}', '2026-04-03 01:00:00', 1, unhex('ff41'), now()), \
         ('00000000-0000-7000-8000-000000000c03', 'two', '{\"a\": 3}', '2026-04-03 01:00:00', 1, 'also', now())",
    );
    #[derive(Debug, Deserialize)]
    struct Row {
        id: String,
        distinct_id: String,
        a: i64,
    }
    let source = connect(&fixture).await;
    let pages = EventPages {
        table: "sharded_events".into(),
        columns: "toString(uuid) AS id, distinct_id, JSONExtractInt(properties, 'a') AS a".into(),
        size: 100,
    };
    let page = pages
        .page::<Row>(&source.clickhouse, 1, "2026-04-03", &EventCursor::default())
        .await
        .unwrap();
    let mut good: Vec<_> = page
        .rows
        .iter()
        .map(|row| (row.id.as_str(), row.distinct_id.as_str(), row.a))
        .collect();
    good.sort_unstable();
    assert_eq!(
        good,
        [
            ("00000000-0000-7000-8000-000000000c01", "good", 1),
            ("00000000-0000-7000-8000-000000000c03", "also", 3)
        ]
    );
    assert_eq!(page.unreadable.len(), 1);
    let bad = &page.unreadable[0];
    assert_eq!(bad.columns["distinct_id"].as_deref(), Some("FF41"));
    assert_eq!(bad.columns["a"].as_deref(), Some("32"), "2 as text, in hex");
    assert!(page.next.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn large_events_come_in_smaller_parts() {
    let fixture = Fixture::new("large").await;
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         SELECT generateUUIDv4(), 'large', arrayStringConcat(arrayMap(n -> repeat('x', 1000000), range(8))), '2026-04-04 01:00:00', 1, \
         toString(number), now() FROM numbers(20) SETTINGS max_block_size = 1",
    );
    let source = connect(&fixture).await;
    let pages = EventPages {
        table: "sharded_events".into(),
        columns: "distinct_id, properties".into(),
        size: 20,
    };
    let (mut cursor, mut seen, mut most) = (EventCursor::default(), 0, 0);
    loop {
        let page = pages.page::<Value>(&source.clickhouse, 1, "2026-04-04", &cursor);
        let page = page.await.unwrap();
        seen += page.rows.len();
        most = most.max(page.rows.len());
        let Some(next) = page.next else { break };
        cursor = next;
    }
    assert_eq!(seen, 20);
    assert!(most <= 9, "{most} rows of 8 MB are more than 64 MB");
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_that_would_lose_rows_are_refused() {
    let fixture = Fixture::new("keys_ok").await;
    fixture
        .sql(
            "CREATE TABLE k (a int, b int, c int NOT NULL, d int NOT NULL); \
             INSERT INTO k VALUES (1, 1, 1, 1), (1, 1, 1, 2), (1, 2, 1, 3), (1, NULL, 1, 4), (2, 1, 1, 5); \
             CREATE UNIQUE INDEX ON k (a, d); CREATE UNIQUE INDEX ON k (c, d); \
             CREATE UNIQUE INDEX ON k (c) WHERE a > 1",
        )
        .await;
    let source = connect(&fixture).await;
    let read = async |key: &[(&str, &str)]| {
        let pages = Keyset::new("k", &["a", "b"], key, 2);
        let (mut after, mut rows) = (None, 0);
        loop {
            let page = pages.page(&source.postgres, after.as_ref()).await?;
            rows += page.rows.len();
            after = page.next;
            if after.is_none() {
                return Ok::<_, SourceError>(rows);
            }
        }
    };
    let error = read(&[("a", "integer"), ("b", "integer")]).await;
    assert!(error.unwrap_err().to_string().contains("not unique"));
    // The only unique index on it holds a part of the rows.
    let error = read(&[("c", "integer")]).await;
    assert!(error.unwrap_err().to_string().contains("not unique"));
    let error = read(&[("a", "integer"), ("d", "integer")]).await;
    assert!(error.unwrap_err().to_string().contains("can be null"));
    let rows = read(&[("c", "integer"), ("d", "integer")]).await;
    assert_eq!(rows.unwrap(), 5);
}

async fn accept_all(fixture: &Fixture, report: &Value) {
    let list = report["findings"].as_array().unwrap();
    let ids: Vec<String> = list.iter().map(|f| f["id"].to_string()).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(fixture.run(&args).await.code, 0);
}

fn open(report: &Value) -> Vec<String> {
    let mut report = report.clone();
    let list = report["findings"].as_array_mut().unwrap();
    list.retain(|finding| finding["accepted_at"].is_null());
    findings(&report)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_accepted_finding_does_not_cover_another() {
    let fixture = Fixture::new("accepted_ids").await;
    accept_all(&fixture, &fixture.check().await).await;
    let same = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(open(&same.report()), Vec::<String>::new());
    // Another dashboard in the same environment: the same finding and the same number.
    fixture
        .sql("UPDATE ee_accesscontrol SET resource_id = '999' WHERE resource = 'dashboard'")
        .await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    let report = run.report();
    assert_eq!(run.code, 4);
    let list = open(&report);
    assert_eq!(list.len(), 1, "{list:?}");
    let item = "blocker access [environment 1, single dashboard, viewer]";
    assert!(list[0].contains(item), "{list:?}");
    accept_all(&fixture, &report).await;
    // The same rule in another environment is a finding of its own.
    fixture
        .sql("UPDATE ee_accesscontrol SET team_id = 2 WHERE resource = 'dashboard'")
        .await;
    let list = open(&fixture.check().await);
    let item = "blocker access [environment 2, single dashboard, viewer]";
    assert!(list.iter().any(|line| line.contains(item)), "{list:?}");
    // Another person with the same trouble, and as many as before.
    accept_all(&fixture, &fixture.check().await).await;
    fixture
        .sql(
            "UPDATE posthog_projectsecretapikey SET scopes = '{project:nonsense}'; \
             UPDATE posthog_personalapikey SET scopes = '{other:read}' WHERE id = 'key-sha256'",
        )
        .await;
    accept_all(&fixture, &fixture.check().await).await;
    fixture
        .sql(
            "UPDATE posthog_personalapikey SET scopes = '{insight:read}' WHERE id = 'key-sha256'; \
             UPDATE posthog_personalapikey SET scopes = '{other:read}' WHERE id = 'key-260000'",
        )
        .await;
    let list = open(&fixture.check().await);
    let found = list
        .iter()
        .any(|line| line.contains("api keys [other:read]"));
    assert!(found, "{list:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tables_that_nothing_copies_are_named() {
    let fixture = Fixture::new("left").await;
    let more: String = (0..250)
        .map(|n| format!("CREATE TABLE fork_{n} (id int, note text); INSERT INTO fork_{n} VALUES (1, repeat('x', 9000)); "))
        .collect();
    fixture
        .sql(
            &("CREATE TABLE posthog_revokedteamsecrettoken (id int); INSERT INTO posthog_revokedteamsecrettoken VALUES (1); \
               CREATE TABLE posthog_filesystem (id int); INSERT INTO posthog_filesystem VALUES (1); \
               CREATE TABLE posthog_datacolortheme (id int); INSERT INTO posthog_datacolortheme VALUES (1); \
               CREATE TABLE fork_project_access (id int); INSERT INTO fork_project_access VALUES (1); \
               CREATE TABLE product_tours_producttour (id int); INSERT INTO product_tours_producttour VALUES (1), (2); \
               CREATE TABLE posthog_quickfilter (id int); INSERT INTO posthog_quickfilter VALUES (1); \
               CREATE TABLE posthog_alertcheck (id int); INSERT INTO posthog_alertcheck VALUES (1); \
               CREATE TABLE posthog_organizationiprestrictions (id int, enabled bool); \
               INSERT INTO posthog_organizationiprestrictions VALUES (1, true), (2, false); \
               CREATE TABLE fork_empty (id int); "
                .to_owned()
                + more.as_str()),
        )
        .await;
    let report = fixture.check().await;
    for table in [
        "posthog_revokedteamsecrettoken",
        "posthog_filesystem",
        "posthog_datacolortheme",
    ] {
        expect(
            &report,
            &[&format!("warning tables [{table}]"), "is not copied"],
        );
    }
    // Tables of PostHog itself have their name, and are not among those of a fork.
    expect(&report, &["warning products [product tours]", "(2)"]);
    let filters = [
        "warning tables [posthog_quickfilter]",
        "quick filters",
        "(1)",
    ];
    expect(&report, &filters);
    expect(&report, &["info tables [posthog_alertcheck]", "history"]);
    let addresses = "blocker tables [posthog_organizationiprestrictions]";
    expect(&report, &[addresses, "(1)"]);
    expect(&report, &["blocker tables [fork_project_access]", "(1)"]);
    expect(&report, &["warning tables [Postgres]", "outside our map"]);
    // The smallest one is last, after many others.
    let tables = section(&report, "schema")["tables"].as_array().unwrap();
    let title = "Postgres tables with rows outside our map";
    let table = tables.iter().find(|table| table["title"] == title).unwrap();
    let names: Vec<&str> = table["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[0].as_str().unwrap())
        .collect();
    assert!(names.len() > 250, "{}", names.len());
    assert!(names.contains(&"fork_project_access"));
    assert!(!names.contains(&"fork_empty"));
    assert!(
        names.iter().all(|name| !name.starts_with("posthog_")),
        "{names:?}"
    );
    assert_eq!(table["more"].as_u64().unwrap_or(0), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn unrelated_files_do_not_hide_lost_recordings() {
    let mut fixture = Fixture::new("lost_rec").await;
    // `x1` has files. One has none, one has its blocks in the next month, and one was
    // deleted.
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, \
           max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted) VALUES \
         ('x1', 1, 'a', toDateTime64('2026-01-05 00:00:00', 6), toDateTime64('2026-01-05 00:00:00', 6), [], [], [], 1, 36500, 0), \
         ('gone', 1, 'a', toDateTime64('2026-01-05 00:00:00', 6), toDateTime64('2026-01-05 00:00:00', 6), [], [], [], 1, 36500, 0), \
         ('crossing', 1, 'a', toDateTime64('2026-01-31 23:59:00', 6), toDateTime64('2026-01-31 23:59:00', 6), [], [], [], 1, 36500, 0), \
         ('crossing', 1, 'a', toDateTime64('2026-02-01 00:01:00', 6), toDateTime64('2026-02-01 00:01:00', 6), [toDateTime64('2026-02-01 00:01:00', 6)], [toDateTime64('2026-02-01 00:01:00', 6)], ['s3://posthog/session_recordings/30d/1760000009000-00000000000000aa?range=bytes=298-786'], 1, 36500, 0), \
         ('erased', 1, 'a', toDateTime64('2026-01-05 00:00:00', 6), toDateTime64('2026-01-05 00:00:00', 6), [], [], [], 1, 36500, 1)",
    );
    let store = std::env::temp_dir().join(format!("migrate-{}", fixture.name));
    let _ = std::fs::remove_dir_all(&store);
    // Files of `x1`, of a session that the index does not know, and of one with the name
    // of the lost one in another project.
    for session in ["1/session_id/x1", "1/session_id/x2", "2/session_id/gone"] {
        let data = store.join(format!("posthog/session_recordings/team_id/{session}/data"));
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("1-2"), "x").unwrap();
    }
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
    let endpoint = format!("file://{}", store.display());
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    let lost = ["warning recordings", "neither blocks nor files"];
    let report = fixture.check().await;
    expect(&report, &[lost[0], lost[1], "(1)"]);

    // If not all files can be seen, nobody knows.
    fixture.set("MIGRATE_MAX_OBJECTS", "2");
    let run = fixture.run(&["check", "--format", "json"]).await;
    std::fs::remove_dir_all(&store).unwrap();
    assert_eq!(run.code, 1);
    let open = unanswered(&run.report(), "recordings");
    assert!(open.contains("too many objects"), "{open}");
    assert!(open.contains("sessions without blocks"), "{open}");
}

#[tokio::test(flavor = "multi_thread")]
async fn damaged_values_and_wrong_keys_are_told_apart() {
    let fixture = Fixture::new("damaged").await;
    let vectors = std::fs::read_to_string(common::root().join("secrets/vectors.json")).unwrap();
    let vectors: Value = serde_json::from_str(&vectors).unwrap();
    let cases = vectors["encrypted_fields"].as_array().unwrap();
    let token = cases
        .iter()
        .filter_map(|case| case["stored"].as_str())
        .find(|text| text.starts_with("gAAAAA"))
        .unwrap();
    // One is whole, one is cut.
    fixture
        .sql(&format!(
            "CREATE TABLE posthog_integration (id int PRIMARY KEY, sensitive_config text); \
             INSERT INTO posthog_integration VALUES (1, '{token}'), (2, '{}')",
            &token[..token.len() - 5]
        ))
        .await;
    let report = fixture.check().await;
    let column = "warning secrets [posthog_integration.sensitive_config]";
    expect(&report, &[column, "are not whole", "(1)"]);
    assert_eq!(
        fact(
            &report,
            "secrets",
            "posthog_integration.sensitive_config, ids that do not open"
        ),
        "2"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn two_at_once_are_refused() {
    let fixture = Fixture::new("two_runs").await;
    // The second one starts in the middle of the first one.
    let (started, wait) = tokio::sync::oneshot::channel();
    let started = Mutex::new(Some(started));
    let first = fixture.run_until(&["check"], move |line| {
        if line.contains("[1/")
            && let Some(started) = started.lock().unwrap().take()
        {
            let _ = started.send(());
        }
        // Long enough for the other one, which gives up after a moment.
        if line.contains("Cohorts and") {
            std::thread::sleep(Duration::from_secs(4));
        }
        false
    });
    let second = async {
        wait.await.unwrap();
        fixture.run(&["check"]).await
    };
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first.code, 4, "{}", first.said);
    assert!(!matches!(second.code, 0 | 3 | 4), "{}", second.said);
    assert!(second.out.is_empty());
    assert!(!second.said.contains("[1/"), "{}", second.said);
    // The lock ends with the run.
    assert_eq!(fixture.run(&["check"]).await.code, 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn waits_for_a_source_without_free_memory() {
    let mut fixture = Fixture::new("memory").await;
    fixture.set("MIGRATE_MIN_FREE_MEMORY_MB", "100000000");
    fixture.set("MIGRATE_MAX_PAUSE_MINUTES", "0");
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 1);
    assert!(run.said.contains("of memory are left"), "{}", run.said);
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_and_stores_wait_for_the_load_too() {
    let fixture = Fixture::new("pg_load").await;
    let config = Config::load(fixture.environment.clone(), None, None).unwrap();
    let mut limits = config.limits.clone();
    // No load is that low.
    limits.max_load = -1.0;
    limits.max_pause = Duration::from_millis(100);
    let gate = Gate::new(limits, CancellationToken::new(), |_| {});
    let source = Source::connect(&config, gate).await.unwrap();
    let row = source.postgres.query("SELECT 1").scalar::<i32>().await;
    assert!(matches!(row, Err(SourceError::Busy(_))), "{row:?}");
    let store = &source.stores[0];
    let list = store.list("posthog", "session_recordings", 10, Duration::from_secs(5));
    assert!(matches!(list.await, Err(SourceError::Busy(_))));
    let size = store.size("posthog", "session_recordings/30d/a").await;
    assert!(matches!(size, Err(SourceError::Busy(_))), "{size:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_keeps_to_its_memory_and_off_the_disk() {
    let mut fixture = Fixture::new("spill").await;
    fixture.set("MIGRATE_MAX_MEMORY_MB", "100");
    let source = connect(&fixture).await;
    let start = clickhouse(&fixture.name, "SELECT toUnixTimestamp64Micro(now64(6))");
    for sql in [
        "SELECT count() AS n FROM (SELECT number FROM numbers(20000000) GROUP BY number)",
        "SELECT number AS n FROM numbers(50000000) ORDER BY cityHash64(number) LIMIT 1 OFFSET 40000000",
    ] {
        let result = source.clickhouse.query(sql).all::<Value>().await;
        let error = result.unwrap_err();
        assert!(
            matches!(error, SourceError::TooLarge { .. }),
            "{sql}: {error}"
        );
    }
    let seen = clickhouse(
        &fixture.name,
        &format!(
            "SYSTEM FLUSH LOGS; SELECT count(), max(memory_usage) < 200000000, \
             sum(ProfileEvents['ExternalAggregationWritePart'] + ProfileEvents['ExternalSortWritePart'] \
               + ProfileEvents['ExternalProcessingFilesTotal']) \
             FROM system.query_log WHERE type = 'ExceptionWhileProcessing' \
             AND log_comment = 'migrate (read only)' AND current_database = currentDatabase() \
             AND event_time_microseconds >= fromUnixTimestamp64Micro({})",
            start.trim()
        ),
    );
    assert_eq!(seen, "2\t1\t0\n");
    // Neither does a large result, which ClickHouse holds back until it is whole.
    let query = source
        .clickhouse
        .query("SELECT number AS n FROM numbers(900000)");
    let rows = query.all::<Value>().await.unwrap();
    assert_eq!(rows.len(), 900_000);
    let files = clickhouse(
        &fixture.name,
        &format!(
            "SYSTEM FLUSH LOGS; SELECT count() > 0, sum(ProfileEvents['ExternalProcessingFilesTotal']) \
             FROM system.query_log WHERE type = 'QueryFinish' AND log_comment = 'migrate (read only)' \
             AND current_database = currentDatabase() \
             AND event_time_microseconds >= fromUnixTimestamp64Micro({})",
            start.trim()
        ),
    );
    assert_eq!(files, "1\t0\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_time_for_counting_can_be_set() {
    let mut fixture = Fixture::new("counting").await;
    fixture
        .sql(
            "CREATE VIEW posthog_datadeletionrequest AS \
             SELECT 1 AS id, 'pending' AS status FROM pg_sleep(3)",
        )
        .await;
    fixture.set("MIGRATE_COUNT_SECONDS", "1");
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_ne!(unanswered(&run.report(), "deletes"), "[]");
    assert_eq!(run.code, 1);
    fixture.set("MIGRATE_COUNT_SECONDS", "10");
    let report = fixture.check().await;
    assert_eq!(unanswered(&report, "deletes"), "[]");
    expect(
        &report,
        &["blocker deletes [posthog_datadeletionrequest]", "(1)"],
    );
    fixture.set("MIGRATE_COUNT_SECONDS", "61");
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 2);
    assert!(run.said.contains("MIGRATE_COUNT_SECONDS"), "{}", run.said);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_speed_limit_holds_for_postgres_too() {
    let mut fixture = Fixture::new("speed").await;
    fixture.set("MIGRATE_COPY_MB_PER_SECOND", "1");
    let source = connect(&fixture).await;
    let start = Instant::now();
    for _ in 0..2 {
        let query = source.postgres.query("SELECT repeat('x', 1000000)");
        query.rows().await.unwrap();
    }
    let took = start.elapsed();
    assert!(took > Duration::from_millis(1500), "{took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_that_cannot_be_written_is_noticed_at_the_start() {
    let fixture = Fixture::new("json_path").await;
    let missing = std::env::temp_dir().join("no-such-directory/report.json");
    let run = fixture
        .run(&["check", "--json", missing.to_str().unwrap()])
        .await;
    assert_eq!(run.code, 2, "{}", run.said);
    assert!(!run.said.contains("[1/"), "{}", run.said);
    let path = std::env::temp_dir().join(format!("{}.json", fixture.name));
    let run = fixture
        .run(&["check", "--json", path.to_str().unwrap()])
        .await;
    assert_eq!(run.code, 4);
    let report: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(report["result"], "blocked");
    std::fs::remove_file(path).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn flags_with_cohorts_that_depend_on_events() {
    let fixture = Fixture::new("behaviour").await;
    let flag = |id: i32, cohort: &str| {
        format!(
            "INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, created_at) VALUES \
             ({id}, 1, 'f{id}', '', '{{\"groups\": [{{\"properties\": [{{\"key\": \"id\", \"type\": \"cohort\", \
             \"value\": {cohort}}}]}}]}}', true, now()); "
        )
    };
    let cohort = |id: i32, is_static: bool, condition: &str| {
        format!(
            "INSERT INTO posthog_cohort (id, team_id, name, filters, is_static) VALUES ({id}, 1, '', \
             '{{\"properties\": {{\"type\": \"AND\", \"values\": [{condition}]}}}}', {is_static}); "
        )
    };
    let behaviour = r#"{"type": "behavioral", "key": "x", "value": "performed_event"}"#;
    let sql = [
        cohort(
            20,
            false,
            r#"{"type": "cohort", "key": "id", "value": "1"}"#,
        ),
        cohort(21, true, behaviour),
        cohort(22, false, r#"{"type": "person", "key": "a", "value": "b"}"#),
        flag(20, "1"),
        // Through another cohort, and one in the oldest form.
        flag(21, "\"20\""),
        flag(22, "2"),
        // A list of members, and one about persons.
        flag(23, "21"),
        flag(24, "22"),
    ];
    fixture.sql(&sql.concat()).await;
    let report = fixture.check().await;
    expect(
        &report,
        &["blocker flags [20, 21, 22]", "depend on events", "(3)"],
    );
}

/// What the source does at its own times and the new instance does not.
#[tokio::test(flavor = "multi_thread")]
async fn times_of_exports_and_flags_that_switch_themselves_off() {
    let fixture = Fixture::new("own_times").await;
    fixture
        .sql(
            r#"ALTER TABLE posthog_featureflag ADD rollback_conditions jsonb;
            INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, created_at, rollback_conditions) VALUES
              (30, 1, 'f30', '', '{"groups": []}', true, now(), '[{"threshold": 5}]'),
              (31, 1, 'f31', '', '{"groups": []}', true, now(), '[]'),
              (32, 1, 'f32', '', '{"groups": []}', true, now(), 'null'),
              (33, 1, 'f33', '', '{"groups": []}', false, now(), '[{"threshold": 5}]');
            CREATE TABLE posthog_batchexportdestination (id int PRIMARY KEY, type varchar(64), config jsonb);
            INSERT INTO posthog_batchexportdestination VALUES (1, 'S3', '{}'), (2, 'Snowflake', '{}');
            CREATE TABLE posthog_batchexport (id int PRIMARY KEY, team_id int, name text, destination_id int,
              "interval" varchar(64), paused bool, deleted bool, timezone varchar(240) NOT NULL DEFAULT 'UTC',
              interval_offset int, start_at timestamptz, end_at timestamptz);
            INSERT INTO posthog_batchexport VALUES
              (1, 1, 'zone', 1, 'day', false, false, 'Europe/Berlin', NULL, NULL, NULL),
              (2, 1, 'hour', 1, 'week', false, false, 'UTC', 3600, NULL, NULL),
              (3, 1, 'later', 1, 'hour', false, false, 'UTC', NULL, '2100-01-01Z', NULL),
              (4, 1, 'ends', 1, 'hour', false, false, 'UTC', NULL, NULL, '2100-01-01Z'),
              (5, 1, 'began', 1, 'day', false, false, 'UTC', 0, '2020-01-01Z', NULL),
              (6, 1, 'hourly', 1, 'hour', false, false, 'Europe/Berlin', NULL, NULL, NULL),
              (7, 1, 'elsewhere', 2, 'day', false, false, 'Europe/Berlin', NULL, NULL, NULL),
              (8, 1, 'off', 1, 'day', true, false, 'Europe/Berlin', NULL, NULL, NULL)"#,
        )
        .await;
    let report = fixture.check().await;
    expect(&report, &["warning batch_exports [times]", "(4)"]);
    expect(&report, &["warning flags [rollback_conditions]", "(1)"]);
    // An older version, with only some of the columns.
    fixture
        .sql(
            "ALTER TABLE posthog_featureflag DROP rollback_conditions; \
             ALTER TABLE posthog_batchexport DROP timezone, DROP interval_offset",
        )
        .await;
    let report = fixture.check().await;
    expect(&report, &["warning batch_exports [times]", "(2)"]);
    assert!(matching(&report, &["rollback_conditions"]).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn people_who_will_be_shut_out() {
    let fixture = Fixture::new("shut_out").await;
    // User 1 has a second factor, 2 has never finished theirs.
    fixture
        .sql(
            "UPDATE posthog_organization SET enforce_2fa = true WHERE slug = 'example-org'; \
             UPDATE posthog_personalapikey SET scopes = '{insight:read,batch_import:write}' WHERE id = 'key-sha256'",
        )
        .await;
    let report = fixture.check().await;
    let found = matching(&report, &["warning users", "requires a second factor"]);
    assert_eq!(found.len(), 1, "{:?}", findings(&report));
    let item = found[0].split(['[', ']']).nth(1).unwrap();
    let ids: Vec<&str> = item.trim_start_matches("users ").split(", ").collect();
    assert!(ids.contains(&"2") && !ids.contains(&"1"), "{item}");
    expect(&report, &["warning api keys [batch_import:write]", "(1)"]);
    assert!(matching(&report, &["api keys [insight:read]"]).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn findings_add_up_over_the_units() {
    let fixture = Fixture::new("sums").await;
    let stores: [Box<dyn Progress>; 2] = [
        Box::new(MemoryProgress::default()),
        Box::new(TargetProgress::new(fixture.target.clone(), "one")),
    ];
    for store in stores {
        let day = |day: &str| UnitId::new("events", format!("1/{day}"));
        let finding = |ids: &[&str]| Finding {
            severity: Severity::Warning,
            entity: "events".into(),
            item: String::new(),
            reason: "is late".into(),
            count: i64::try_from(ids.len()).unwrap(),
            ids: Some(Fingerprint::of(ids)),
        };
        let unit = Unit::default();
        let save = async |id: &UnitId, ids: &[&str]| {
            let list = [finding(ids)];
            let list = if ids.is_empty() { &[][..] } else { &list[..] };
            store.save(id, &unit, "copy", list).await.unwrap();
            let found = store.findings().await.unwrap();
            found.first().map(|f| (f.finding.count, f.finding.ids))
        };
        save(&day("2026-03-01"), &["a", "b"]).await;
        let all = Some((3, Some(Fingerprint::of(["a", "b", "c"]))));
        assert_eq!(save(&day("2026-03-02"), &["c"]).await, all);
        // The same unit again, such as after an interruption, adds nothing.
        assert_eq!(save(&day("2026-03-02"), &["c"]).await, all);
        let id = store.findings().await.unwrap()[0].id;
        store.accept(&[id]).await.unwrap();
        // As many as before, but another one.
        save(&day("2026-03-02"), &["d"]).await;
        let found = store.findings().await.unwrap();
        assert_eq!((found[0].finding.count, found[0].accepted_at), (3, None));
        let left = Some((1, Some(Fingerprint::of(["d"]))));
        assert_eq!(save(&day("2026-03-01"), &[]).await, left);
        assert_eq!(save(&day("2026-03-02"), &[]).await, None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupt_ends_the_query_at_the_source() {
    let fixture = Fixture::new("stop").await;
    let config = Config::load(fixture.environment.clone(), None, None).unwrap();
    let cancel = CancellationToken::new();
    let gate = Gate::new(config.limits.clone(), cancel.clone(), |_| {});
    let source = Source::connect(&config, gate).await.unwrap();
    let running = || {
        let sql = "SELECT count() FROM system.processes WHERE query LIKE '%stopslow%' \
                   AND query NOT LIKE '%processes%'";
        clickhouse(&fixture.name, sql).trim().to_owned()
    };
    let query = "SELECT sum(cityHash64(number)) AS stopslow FROM numbers(1000000000000)";
    let query = source.clickhouse.query(query);
    let (result, ()) = tokio::join!(query.all::<Value>(), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(running(), "1");
        cancel.cancel();
    });
    assert!(matches!(result, Err(SourceError::Cancelled)), "{result:?}");
    let start = Instant::now();
    while running() != "0" {
        assert!(start.elapsed() < Duration::from_secs(10), "still running");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
