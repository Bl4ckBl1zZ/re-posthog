//! Ways in which data or access rules could get lost while `check` says that all is well.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use app_migrate::check::events::{Batch, count_keys_in};
use app_migrate::config::Config;
use app_migrate::progress::{
    Finding, Fingerprint, MemoryProgress, Progress, Severity, TargetProgress, Unit, UnitId,
    obstacles,
};
use app_migrate::schema::ClickHouseSchema;
use app_migrate::source::paging::{EventCursor, EventPages, Keyset};
use app_migrate::source::{Gate, Source, SourceError};
use chrono::Utc;
use common::{Fixture, clickhouse, findings};
use serde_json::{Value, json};
use sqlx::Row as _;
use tokio_util::sync::CancellationToken;

async fn connect(fixture: &Fixture) -> Source {
    let config = Config::load(fixture.environment.clone(), None, None).unwrap();
    let gate = Gate::new(config.limits.clone(), CancellationToken::new(), |_| {});
    Source::connect(&config, gate).await.unwrap()
}

fn matching(report: &Value, parts: &[&str]) -> Vec<String> {
    let mut list = findings(report);
    list.retain(|line| parts.iter().all(|part| line.contains(part)));
    list
}

#[track_caller]
fn expect(report: &Value, parts: &[&str]) {
    let all = findings(report).join("\n");
    assert!(
        !matching(report, parts).is_empty(),
        "no finding with {parts:?} in\n{all}"
    );
}

#[track_caller]
fn expect_none(report: &Value, parts: &[&str]) {
    assert_eq!(matching(report, parts), Vec::<String>::new());
}

fn section<'a>(report: &'a Value, id: &str) -> &'a Value {
    let sections = report["sections"].as_array().unwrap();
    sections.iter().find(|section| section["id"] == id).unwrap()
}

fn open_questions(report: &Value, id: &str) -> String {
    section(report, id)["unanswered"].to_string()
}

fn table<'a>(report: &'a Value, id: &str, title: &str) -> &'a Vec<Value> {
    let tables = section(report, id)["tables"].as_array().unwrap();
    let table = tables.iter().find(|table| table["title"] == title);
    table.unwrap()["rows"].as_array().unwrap()
}

fn skipped(report: &Value, entity: &str, reason: &str) -> i64 {
    let list = report["skipped"].as_array().unwrap().iter();
    let list = list.filter(|s| s["entity"] == entity && s["reason"] == reason);
    list.map(|s| s["count"].as_i64().unwrap()).sum()
}

async fn accept_all(fixture: &Fixture, report: &Value) {
    let list = report["findings"].as_array().unwrap();
    let ids: Vec<String> = list.iter().map(|f| f["id"].to_string()).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(fixture.run(&args).await.code, 0);
}

fn both_stores(fixture: &Fixture) -> [Box<dyn Progress>; 2] {
    [
        Box::new(MemoryProgress::default()),
        Box::new(TargetProgress::new(fixture.target.clone(), "one")),
    ]
}

fn finding(severity: Severity, ids: Option<&[&str]>) -> Finding {
    Finding {
        severity,
        entity: "events".into(),
        item: String::new(),
        reason: "is late".into(),
        count: ids.map_or(2, |ids| i64::try_from(ids.len()).unwrap()),
        ids: ids.map(Fingerprint::of),
    }
}

// Progress: what is accepted, and what is still open.

#[tokio::test(flavor = "multi_thread")]
async fn accepting_after_an_interruption_covers_nothing_new() {
    let fixture = Fixture::new("cut_accept").await;
    accept_all(&fixture, &fixture.check().await).await;
    // Another dashboard with the same rule, and a run that ends before it looks at that.
    fixture
        .sql("UPDATE ee_accesscontrol SET resource_id = '999' WHERE resource = 'dashboard'")
        .await;
    let run = fixture
        .run_until(&["check", "--fresh"], |line| line.contains("[2/"))
        .await;
    assert_eq!(run.code, 5, "{}", run.said);
    // The operator accepts what the last whole report showed.
    let ids: Vec<(i64,)> = sqlx::query_as("SELECT id FROM migration_findings")
        .fetch_all(&fixture.target)
        .await
        .unwrap();
    let ids: Vec<String> = ids.iter().map(|id| id.0.to_string()).collect();
    let args: Vec<&str> = ["accept"]
        .into_iter()
        .chain(ids.iter().map(String::as_str))
        .collect();
    assert_eq!(fixture.run(&args).await.code, 0);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 4, "{}", run.said);
    let report = run.report();
    let list = report["findings"].as_array().unwrap().iter();
    let open: Vec<&str> = list
        .filter(|f| f["accepted_at"].is_null())
        .map(|f| f["item"].as_str().unwrap())
        .collect();
    assert_eq!(open, ["environment 1, single dashboard, viewer"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ids_known_on_one_side_only_are_not_covered() {
    let fixture = Fixture::new("one_side").await;
    let id = UnitId::new("events", "1/2026-03-01");
    let known = finding(Severity::Warning, Some(&["a", "b"]));
    let unknown = finding(Severity::Warning, None);
    for store in both_stores(&fixture) {
        for (before, now) in [(&unknown, &known), (&known, &unknown)] {
            let save = async |finding: &Finding| {
                let list = std::slice::from_ref(finding);
                store
                    .save(&id, &Unit::default(), "copy", list)
                    .await
                    .unwrap();
                store.findings().await.unwrap().remove(0)
            };
            let found = save(before).await;
            store.accept(&[found.id]).await.unwrap();
            assert!(save(before).await.accepted_at.is_some());
            assert!(save(now).await.accepted_at.is_none());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_worst_unit_decides_how_severe_a_finding_is() {
    let fixture = Fixture::new("worst").await;
    for store in both_stores(&fixture) {
        let day = |day: &str| UnitId::new("events", format!("1/{day}"));
        let save = async |id: UnitId, severity| {
            let list = [finding(severity, Some(&["a"]))];
            store
                .save(&id, &Unit::default(), "copy", &list)
                .await
                .unwrap();
            let found = store.findings().await.unwrap().remove(0);
            (found.finding.severity, found.finding.count)
        };
        let blocker = Severity::Blocker;
        assert_eq!(save(day("2026-03-01"), blocker).await, (blocker, 1));
        // The one that is saved last does not decide.
        assert_eq!(save(day("2026-03-02"), Severity::Info).await, (blocker, 2));
        assert_eq!(
            save(day("2026-03-01"), Severity::Warning).await,
            (Severity::Warning, 2)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_units_at_once_add_up() {
    let fixture = Fixture::new("at_once").await;
    let store = TargetProgress::new(fixture.target.clone(), "one");
    let save = |n: usize| {
        let store = &store;
        async move {
            let id = UnitId::new("events", format!("1/{n}"));
            let name = n.to_string();
            let list = [finding(Severity::Warning, Some(&[&name]))];
            let unit = Unit::default();
            store.save(&id, &unit, "copy", &list).await.unwrap();
        }
    };
    futures::future::join_all((0..20).map(save)).await;
    let found = store.findings().await.unwrap();
    let names: Vec<String> = (0..20).map(|n| n.to_string()).collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].finding.count, 20);
    assert_eq!(found[0].finding.ids, Some(Fingerprint::of(names)));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cutover_waits_for_everything() {
    let fixture = Fixture::new("obstacles").await;
    for store in both_stores(&fixture) {
        let store = &*store;
        let left = async || obstacles(store, &["events"]).await.unwrap().join("\n");
        let all = left().await;
        assert!(all.contains("has not run to its end"), "{all}");
        assert!(all.contains("events: nothing is copied yet"), "{all}");
        let done = Unit {
            completed_at: Some(Utc::now()),
            ..Unit::default()
        };
        let run = UnitId::new("check", "run");
        let day = UnitId::new("events", "1/2026-03-01");
        store.save(&run, &done, "check", &[]).await.unwrap();
        store
            .save(&day, &Unit::default(), "copy", &[])
            .await
            .unwrap();
        assert_eq!(left().await, "events: 1 of 1 parts are not done");
        let lost = Unit {
            read: 5,
            written: 3,
            skipped: 1,
            ..done.clone()
        };
        store.save(&day, &lost, "copy", &[]).await.unwrap();
        let all = left().await;
        assert!(all.contains("read 5, but wrote 3 and skipped 1"), "{all}");
        let good = Unit { skipped: 2, ..lost };
        let blocker = [finding(Severity::Blocker, Some(&["a"]))];
        store.save(&day, &good, "copy", &blocker).await.unwrap();
        let all = left().await;
        assert!(all.contains("neither solved nor accepted"), "{all}");
        let id = store.findings().await.unwrap()[0].id;
        store.accept(&[id]).await.unwrap();
        assert_eq!(left().await, "");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_question_can_be_accepted() {
    let mut fixture = Fixture::new("open_ok").await;
    fixture
        .sql(
            "CREATE VIEW posthog_datadeletionrequest AS \
             SELECT 1 AS id, 'pending' AS status FROM pg_sleep(3)",
        )
        .await;
    fixture.set("MIGRATE_COUNT_SECONDS", "1");
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1);
    accept_all(&fixture, &run.report()).await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 3, "{}", run.said);
    let report = run.report();
    let question = &section(&report, "deletes")["unanswered"][0];
    assert_eq!(question["accepted"], true, "{question}");
    let text = fixture.run(&["check"]).await.out;
    assert!(text.contains("NOT CHECKED, accepted"), "{text}");
    // The same question with another problem is asked again.
    fixture
        .sql(
            "CREATE OR REPLACE VIEW posthog_datadeletionrequest AS \
             SELECT 1 / (random() * 0)::int AS id, 'pending' AS status",
        )
        .await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1, "{}", run.said);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clickhouse_with_posthog_in_it_is_no_target() {
    let mut fixture = Fixture::new("ch_target").await;
    let port = common::ch_port();
    // By another address than that of the source.
    fixture.set("CLICKHOUSE_URL", &format!("http://localhost:{port}"));
    let name = fixture.name.clone();
    fixture.set("CLICKHOUSE_USER", &name);
    fixture.set("CLICKHOUSE_PASSWORD", common::PASSWORD);
    fixture.set("CLICKHOUSE_DATABASE", &name);
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 2, "{}", run.said);
    assert!(
        run.said.contains("target ClickHouse holds tables"),
        "{}",
        run.said
    );
}

// Reading: pages, and rows that a server leaves out.

#[tokio::test(flavor = "multi_thread")]
async fn events_with_null_and_bytes_that_are_not_text() {
    let fixture = Fixture::new("null_utf8").await;
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) VALUES \
         ('00000000-0000-7000-8000-000000000c01', 'one', '{\"a\": 1}', '2026-04-03 01:00:00', 1, 'good', now()), \
         ('00000000-0000-7000-8000-000000000c02', 'two', '{}', '2026-04-03 01:00:00', 1, unhex('ff41'), now())",
    );
    let source = connect(&fixture).await;
    let pages = EventPages {
        table: "sharded_events".into(),
        // Null in both rows, of which only one can be read.
        columns: "distinct_id, nullIf(event, event) AS nothing".into(),
        size: 100,
        without: None,
    };
    let first = EventCursor::default();
    let page = pages.page::<Value>(&source.clickhouse, 1, "2026-04-03", &first);
    let page = page.await.unwrap();
    assert_eq!(page.rows, [json!({"distinct_id": "good", "nothing": null})]);
    assert_eq!(page.unreadable.len(), 1);
    let columns = &page.unreadable[0].columns;
    assert_eq!(columns["distinct_id"].as_deref(), Some("FF41"));
    assert_eq!(columns["nothing"], None);
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_pages_are_cut_by_their_size() {
    let fixture = Fixture::new("pg_bytes").await;
    // 25 rows of 4 MB, not packed, between small ones.
    fixture
        .sql(
            "CREATE TABLE large (id int PRIMARY KEY, body text NOT NULL); \
             ALTER TABLE large ALTER body SET STORAGE EXTERNAL; \
             INSERT INTO large SELECT n, repeat('x', CASE WHEN n BETWEEN 500 AND 524 \
             THEN 4000000 ELSE 10 END) FROM generate_series(1, 1000) n",
        )
        .await;
    let source = connect(&fixture).await;
    let pages = Keyset::new("large", &["id", "body"], &[("id", "integer")], 1000);
    let (mut after, mut seen, mut most) = (None, Vec::new(), 0);
    loop {
        let page = pages.page(&source.postgres, after.as_ref()).await.unwrap();
        let bytes = page.rows.iter().map(|row| row.get::<&str, _>("body").len());
        most = most.max(bytes.sum::<usize>());
        seen.extend(page.rows.iter().map(|row| row.get::<i32, _>("id")));
        // A page that was cut is not the last one, however few rows it has.
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen, (1..=1000).collect::<Vec<_>>());
    assert!(most < 80_000_000, "a page of {most} bytes");
    // Without pages there is an end too.
    let query = source
        .postgres
        .query("SELECT repeat('x', 4000000) FROM generate_series(1, 100)");
    let error = query.rows().await.unwrap_err();
    assert!(matches!(error, SourceError::TooLarge { .. }), "{error}");
    let one = source.postgres.query("SELECT 1").scalar::<i32>().await;
    assert_eq!(one.unwrap(), 1, "the next query works");
}

#[tokio::test(flavor = "multi_thread")]
async fn counting_persons_stays_off_the_disk() {
    let fixture = Fixture::new("temp_files").await;
    // Three persons share a uuid, across the border between two ranges of 100,000 too.
    // Every tenth distinct id belongs to nobody, every seventh to a deleted person.
    fixture
        .sql(
            "INSERT INTO posthog_person SELECT 1000 + n, lpad(to_hex(n / 3), 32, '0')::uuid, 1, now(), '{}', \
             NULL, false, 0, NULL, n % 7 = 0 FROM generate_series(0, 299999) n; \
             INSERT INTO posthog_persondistinctid SELECT 1000 + n, 'd' || n, \
             CASE WHEN n % 10 = 0 THEN 9000000 + n ELSE 1000 + n END, 1, 0, false \
             FROM generate_series(0, 299999) n; \
             INSERT INTO posthog_cohortpeople SELECT 1000 + n, 3, 1000 + n / 2, NULL \
             FROM generate_series(0, 249999) n; \
             ANALYZE posthog_person; ANALYZE posthog_persondistinctid; ANALYZE posthog_cohortpeople;",
        )
        .await;
    let temporary = async || {
        // Sessions tell their numbers when they are idle, at most once a second.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let sql = "SELECT temp_files FROM pg_stat_database WHERE datname = current_database()";
        let count = sqlx::query_scalar::<_, i64>(sql);
        count.fetch_one(&fixture.postgres).await.unwrap()
    };
    let before = temporary().await;
    let report = fixture.check().await;
    assert_eq!(temporary().await, before, "files on the source's disk");
    assert_eq!(open_questions(&report, "persons"), "[]");

    let one = async |sql: &'static str| {
        let count = sqlx::query_scalar::<_, i64>(sql);
        count.fetch_one(&fixture.postgres).await.unwrap()
    };
    let twins = one(
        "SELECT count(*) FROM (SELECT FROM posthog_person WHERE NOT is_deleted \
         GROUP BY team_id, uuid HAVING count(*) > 1) t",
    );
    let twins = twins.await;
    assert!(twins > 90_000);
    let same = ["persons [posthog_person]", "more than one person"];
    expect(&report, &[same[0], same[1], &format!("({twins})")]);
    // Those of deleted persons count too: nothing would be left of them.
    let orphans = one(
        "SELECT count(*) FROM posthog_persondistinctid d WHERE NOT is_deleted AND NOT EXISTS \
         (SELECT FROM posthog_person p WHERE p.id = d.person_id AND p.team_id = d.team_id AND NOT p.is_deleted)",
    );
    let orphans = orphans.await;
    assert!(orphans > 60_000);
    assert_eq!(
        skipped(&report, "distinct ids", "they belong to no person"),
        orphans
    );
    let members = table(&report, "persons", "Members of static cohorts");
    let expected =
        one("SELECT count(DISTINCT person_id) FROM posthog_cohortpeople WHERE cohort_id = 3");
    let expected = expected.await;
    let row = members[0].as_array().unwrap();
    assert!(row.contains(&json!(expected)), "{row:?} has no {expected}");
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_hidden_by_a_policy_are_noticed() {
    let mut fixture = Fixture::new("policies").await;
    let name = fixture.name.clone();
    fixture
        .sql(&format!(
            "DROP ROLE IF EXISTS {name}_reader; CREATE ROLE {name}_reader LOGIN PASSWORD '{0}'; \
             GRANT USAGE ON SCHEMA public TO {name}_reader; \
             GRANT SELECT ON ALL TABLES IN SCHEMA public TO {name}_reader; \
             ALTER TABLE posthog_featureflag ENABLE ROW LEVEL SECURITY; \
             CREATE POLICY own ON posthog_featureflag USING (team_id = 2)",
            common::PASSWORD
        ))
        .await;
    let url = fixture.get("MIGRATE_SOURCE_POSTGRES_URL");
    let url = url.replace("//posthog:", &format!("//{name}_reader:"));
    fixture.set("MIGRATE_SOURCE_POSTGRES_URL", &url);
    clickhouse(
        &name,
        &format!("CREATE ROW POLICY own ON {name}.sharded_events USING team_id = 1 TO {name}"),
    );
    let run = fixture.run(&["check", "--format", "json"]).await;
    clickhouse(
        &name,
        &format!("DROP ROW POLICY own ON {name}.sharded_events"),
    );
    fixture
        .sql(&format!(
            "DROP OWNED BY {name}_reader; DROP ROLE {name}_reader"
        ))
        .await;
    assert_eq!(run.code, 1, "{}", run.said);
    let report = run.report();
    let sections = report["sections"].as_array().unwrap();
    let open = |text: &str| {
        let questions = sections.iter().map(|section| &section["unanswered"]);
        questions
            .into_iter()
            .any(|open| open.to_string().contains(text))
    };
    assert!(open("rows of sharded_events"), "{report}");
    assert!(open("42501"), "Postgres refuses instead of hiding");
}

// Tables that nobody would look at.

#[tokio::test(flavor = "multi_thread")]
async fn persons_that_are_moved_in_part() {
    let mut fixture = Fixture::new("part_main").await;
    let persons = Fixture::new("part_apart").await;
    persons
        .sql(
            "DROP TABLE posthog_team, posthog_user, posthog_featureflag, posthog_cohort, \
             posthog_persondistinctid; TRUNCATE posthog_cohortpeople; \
             DELETE FROM posthog_group WHERE true",
        )
        .await;
    let url = persons.get("MIGRATE_SOURCE_POSTGRES_URL").to_owned();
    fixture.set("MIGRATE_SOURCE_PERSONS_URL", &url);
    let report = fixture.check().await;
    let missing = "blocker persons [posthog_persondistinctid]";
    expect(&report, &[missing, "no such table"]);
    for table in ["posthog_cohortpeople", "posthog_group"] {
        let item = format!("blocker persons [{table}]");
        expect(&report, &[&item, "is empty in the persons database"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_database_under_two_addresses_is_one() {
    let mut fixture = Fixture::new("two_names").await;
    let url = fixture.get("MIGRATE_SOURCE_POSTGRES_URL");
    let other = url.replace("127.0.0.1", "localhost");
    fixture.set("MIGRATE_SOURCE_PERSONS_URL", &other);
    let report = fixture.check().await;
    expect_none(&report, &["persons", "old copy"]);
    expect_none(&report, &["blocker persons"]);
    assert!(!connect(&fixture).await.has_own_persons_database());
}

#[tokio::test(flavor = "multi_thread")]
async fn clickhouse_tables_with_similar_names() {
    let fixture = Fixture::new("similar").await;
    let fill = "ENGINE = MergeTree ORDER BY tuple() AS SELECT 1 AS team_id, 'x' AS note";
    clickhouse(
        &fixture.name,
        &format!(
            "CREATE TABLE events_archive {fill}; CREATE TABLE person_notes {fill}; \
             CREATE TABLE logs_kept {fill}; \
             CREATE TABLE events AS sharded_events; INSERT INTO events SELECT * FROM sharded_events LIMIT 2"
        ),
    );
    let report = fixture.check().await;
    let rows = table(&report, "schema", "ClickHouse tables with rows").iter();
    let mut left: Vec<&str> = rows
        .filter(|row| row[3] == "nothing reads it")
        .map(|row| row[0].as_str().unwrap())
        .collect();
    left.sort_unstable();
    assert_eq!(
        left,
        [
            "events_archive",
            "fork_only_table",
            "logs_kept",
            "person_notes"
        ]
    );
    for name in left {
        let item = format!("warning tables [{name}]");
        expect(&report, &[&item, "nothing here reads"]);
    }
    expect(&report, &["blocker tables [events]", "holds rows itself"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn hidden_clickhouse_tables_leave_questions_open() {
    let mut fixture = Fixture::new("hidden_2").await;
    let name = fixture.name.clone();
    let user = format!("{name}_ro");
    // Nothing but the events can be seen.
    clickhouse(
        &name,
        &format!(
            "CREATE USER OR REPLACE {user} IDENTIFIED BY '{}'; GRANT SELECT ON system.* TO {user}; \
             GRANT SELECT ON {name}.sharded_events TO {user}",
            common::PASSWORD
        ),
    );
    fixture.set("MIGRATE_SOURCE_CLICKHOUSE_USER", &user);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1);
    for id in ["deletes", "recordings", "products"] {
        let open = open_questions(&run.report(), id);
        assert!(open.contains("may not see every table"), "{id}: {open}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_table_that_is_locked_at_the_start() {
    let fixture = Fixture::new("lock_start").await;
    let mut holder = fixture.postgres.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE posthog_annotation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let run = fixture.run(&["check", "--format", "json"]).await;
    holder.rollback().await.unwrap();
    assert!(matches!(run.code, 1 | 4), "{}", run.said);
    // All the rest is answered.
    expect(&run.report(), &["warning access [environment 2]"]);
}

// Persons and recordings that would not come along.

#[tokio::test(flavor = "multi_thread")]
async fn persons_of_an_environment_that_is_gone() {
    let fixture = Fixture::new("strangers").await;
    fixture
        .sql(
            "INSERT INTO posthog_person SELECT 2000 + n, gen_random_uuid(), 77, now(), '{}', NULL, false, 0, NULL, n = 1 \
             FROM generate_series(1, 4) n",
        )
        .await;
    let report = fixture.check().await;
    let item = "warning persons [environment 77]";
    expect(&report, &[item, "no longer exists", "(3)"]);
    let reason = "their environment no longer exists";
    assert_eq!(skipped(&report, "persons", reason), 3);
}

const PLAYLISTS: &str = "CREATE TABLE posthog_sessionrecordingplaylist (id int PRIMARY KEY, team_id int NOT NULL, \
       deleted boolean NOT NULL DEFAULT false); \
     CREATE TABLE posthog_sessionrecordingplaylistitem (id int PRIMARY KEY, session_id varchar(200), \
       recording_id varchar(200), playlist_id int NOT NULL, deleted boolean); \
     INSERT INTO posthog_sessionrecordingplaylist VALUES (1, 1, false), (2, 1, true); ";

#[tokio::test(flavor = "multi_thread")]
async fn recordings_and_files_that_somebody_wants_to_keep() {
    let mut fixture = Fixture::new("kept").await;
    // `old` is past its retention, and its block is in no store. `fresh` is not.
    clickhouse(
        &fixture.name,
        "TRUNCATE TABLE sharded_session_replay_events; \
         INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, \
           max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days) VALUES \
         ('old', 1, 'a', toDateTime64('2025-01-05 00:00:00', 6), toDateTime64('2025-01-05 00:00:00', 6), \
          [toDateTime64('2025-01-05 00:00:00', 6)], [toDateTime64('2025-01-05 00:00:00', 6)], \
          ['s3://posthog/session_recordings/30d/not-there?range=bytes=0-9'], 1, 30), \
         ('unwanted', 1, 'a', toDateTime64('2025-01-05 00:00:00', 6), toDateTime64('2025-01-05 00:00:00', 6), \
          [toDateTime64('2025-01-05 00:00:00', 6)], [toDateTime64('2025-01-05 00:00:00', 6)], \
          ['s3://posthog/session_recordings/30d/not-there-too?range=bytes=0-9'], 1, 30)",
    );
    fixture
        .sql(&(PLAYLISTS.to_owned() +
            "INSERT INTO posthog_sessionrecordingplaylistitem VALUES (1, 'old', NULL, 1, false), \
               (2, NULL, 'vanished', 1, NULL), (3, 'removed', NULL, 1, true), (4, 'unlisted', NULL, 2, false); \
             CREATE TABLE posthog_uploadedmedia (id uuid PRIMARY KEY, team_id int, media_location text); \
             INSERT INTO posthog_uploadedmedia VALUES \
               ('00000000-0000-4000-8000-000000000901', 1, 'media_uploads/a/one.png'), \
               ('00000000-0000-4000-8000-000000000902', 1, 'media_uploads/a/two.png'), \
               ('00000000-0000-4000-8000-000000000903', 1, NULL); \
             INSERT INTO posthog_sessionrecording VALUES \
               (gen_random_uuid(), 'session-v2', 1, false, NULL, NULL, 's3://posthog/session_recordings_lts/v2/there?range=bytes=0-9'), \
               (gen_random_uuid(), 'session-dir', 1, false, 'session_recordings_lts/team_id/1/session_id/dir', '2023-08-01', NULL)"))
        .await;
    let store = std::env::temp_dir().join(format!("migrate-{}", fixture.name));
    let _ = std::fs::remove_dir_all(&store);
    for file in [
        "media_uploads/a/one.png",
        "session_recordings_lts/v2/there",
        "session_recordings_lts/team_id/1/session_id/dir/data/1-2",
    ] {
        let file = store.join("posthog").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "0123456789").unwrap();
    }
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
    let endpoint = format!("file://{}", store.display());
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    let report = fixture.check().await;

    // Of the fixtures' own pin, `session-lts`, no store has the file.
    expect(&report, &["blocker files [pinned recordings]", "(1)"]);
    expect(&report, &["blocker files [uploaded media]", "(1)"]);
    expect(
        &report,
        &["warning files [uploaded media]", "already lost", "(1)"],
    );
    expect(
        &report,
        &[
            "warning recordings [playlists]",
            "no entry and no file",
            "(1)",
        ],
    );
    expect(
        &report,
        &[
            "info recordings [playlists]",
            "older than their retention",
            "(1)",
        ],
    );
    // Its block is looked for, and only the other one counts as expired.
    expect(
        &report,
        &["blocker recordings", "in none of the stores", "(1)"],
    );
    assert_eq!(
        skipped(&report, "recordings", "older than their retention"),
        1
    );

    // If not all files can be seen, nobody knows.
    fixture.set("MIGRATE_MAX_OBJECTS", "0");
    let run = fixture.run(&["check", "--format", "json"]).await;
    std::fs::remove_dir_all(&store).unwrap();
    assert_eq!(run.code, 1);
    let open = open_questions(&run.report(), "recordings");
    assert!(open.contains("pinned recordings"), "{open}");
    expect_none(&run.report(), &["blocker files"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_block_one_byte_beyond_its_object_is_cut_short() {
    let mut fixture = Fixture::new("one_byte").await;
    let block = |session: &str, last: u32| {
        format!(
            "('{session}', 1, 'a', toDateTime64('2026-01-05 00:00:00', 6), toDateTime64('2026-01-05 00:00:00', 6), \
             [toDateTime64('2026-01-05 00:00:00', 6)], [toDateTime64('2026-01-05 00:00:00', 6)], \
             ['s3://posthog/session_recordings/30d/{session}?range=bytes=0-{last}'], 1, 36500)"
        )
    };
    clickhouse(
        &fixture.name,
        &format!(
            "TRUNCATE TABLE sharded_session_replay_events; \
             INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, \
             max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, \
             retention_period_days) VALUES {}, {}",
            block("whole", 9),
            block("short", 10)
        ),
    );
    let store = std::env::temp_dir().join(format!("migrate-{}", fixture.name));
    let _ = std::fs::remove_dir_all(&store);
    let directory = store.join("posthog/session_recordings/30d");
    std::fs::create_dir_all(&directory).unwrap();
    for name in ["whole", "short"] {
        std::fs::write(directory.join(name), "0123456789").unwrap();
    }
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
    let endpoint = format!("file://{}", store.display());
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    let report = fixture.check().await;
    std::fs::remove_dir_all(&store).unwrap();
    expect(&report, &["warning recordings", "cut short", "(1)"]);
    let rows = table(&report, "recordings", "Where the referenced blocks are");
    let third = rows.iter().find(|row| row[0] == "third").unwrap();
    assert_eq!(third[1], 1, "{third}");
}

#[tokio::test(flavor = "multi_thread")]
async fn looks_that_are_lost_are_counted_by_kind() {
    let fixture = Fixture::new("lost_looks").await;
    let query = |display: &str| {
        format!(
            r#"{{"kind": "DataVisualizationNode", "source": {{"kind": "HogQLQuery", "query": "SELECT 1"}},
            "display": "{display}", "chartSettings": {{"yAxis": [{{"column": "n",
            "settings": {{"display": {{"description": "Sold"}}}}}}]}}}}"#
        )
    };
    let slope = query("SlopeGraph");
    let line = query("ActionsLineGraph");
    fixture
        .sql(&format!(
            "INSERT INTO posthog_dashboarditem (id, team_id, short_id, query, saved, last_modified_at) VALUES \
             (511, 1, 'slope', '{slope}', true, now()), (512, 1, 'line', '{line}', true, now()); \
             CREATE TABLE posthog_quickfilter (id int PRIMARY KEY); \
             CREATE TABLE posthog_quickfiltercontext (id int PRIMARY KEY, quick_filter_id int, context text); \
             INSERT INTO posthog_quickfilter VALUES (1), (2); \
             INSERT INTO posthog_quickfiltercontext VALUES (1, 1, 'dashboards'), (2, 2, 'logs-filters'), \
             (3, 2, 'error-tracking-issue-filters')"
        ))
        .await;
    let report = fixture.check().await;
    let same = "Their results are the same";
    expect(
        &report,
        &[
            "warning insights [name of a column in a chart or table]",
            same,
            "(2)",
        ],
    );
    expect(
        &report,
        &["warning insights [kind of chart that SQL", same, "(1)"],
    );
    let looks = table(&report, "insights", "Lost looks and settings");
    let drawn = looks
        .iter()
        .find(|row| row[2] == "DataVisualizationNode.display");
    assert_eq!(drawn.unwrap()[4], "511");
    expect(&report, &["quick filters of the lists of errors", "(1)"]);
}

// Questions that were answered wrongly.

#[tokio::test(flavor = "multi_thread")]
async fn json_that_only_postgres_can_read() {
    let fixture = Fixture::new("odd_json").await;
    let deep = "[".repeat(200) + "]".repeat(200).as_str();
    fixture
        .sql(&format!(
            "INSERT INTO posthog_dashboarditem (id, team_id, short_id, query, saved, last_modified_at) VALUES \
             (501, 1, 'huge', '{{\"kind\": \"TrendsQuery\", \"n\": 1e400}}', true, now()), \
             (502, 1, 'deep', '{{\"kind\": \"TrendsQuery\", \"n\": {deep}}}', true, now()); \
             INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, has_encrypted_payloads, created_at) \
             VALUES (503, 1, 'huge', '', '{{\"groups\": [], \"payloads\": {{\"true\": 1e400}}}}', true, true, now()); \
             INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, created_at) VALUES \
             (506, 1, 'uses', '', '{{\"groups\": [{{\"properties\": [{{\"type\": \"cohort\", \"key\": \"id\", \"value\": 505}}]}}]}}', true, now()); \
             INSERT INTO posthog_cohort (id, team_id, filters) VALUES (504, 1, '{{\"n\": {deep}}}'), \
             (505, 1, '{{\"properties\": {{\"type\": \"OR\", \"values\": [{{\"type\": \"AND\", \"values\": [ \
               {{\"type\": \"person\", \"key\": \"n\", \"operator\": \"lt\", \"value\": 1e400}}]}}]}}}}')"
        ))
        .await;
    let report = fixture.check().await;
    expect(
        &report,
        &["warning insights [501, 502]", "cannot read", "(2)"],
    );
    // These fail at PostHog too, and are copied as they are.
    expect(&report, &["warning flags [503]", "a number above 1e308"]);
    expect(&report, &["blocker cohorts [504]", "cannot read"]);
    let used = "warning cohorts [505, used by the flags 506]";
    expect(&report, &[used, "a number above 1e308"]);
    let lost = matching(&report, &["cohorts [505", "would be lost"]);
    assert_eq!(lost.len(), 0, "{lost:?}");
    // And the others are still answered.
    expect(&report, &["blocker cohorts [5]", "cannot be converted"]);
    for section in report["sections"].as_array().unwrap() {
        assert_eq!(section["unanswered"], json!([]), "{}", section["id"]);
    }
    for line in matching(&report, &["without any query"]) {
        assert!(!line.contains("501") && !line.contains("502"), "{line}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn encrypted_values_that_are_damaged_at_their_start() {
    let fixture = Fixture::new("start_cut").await;
    let vectors = std::fs::read_to_string(common::root().join("secrets/vectors.json")).unwrap();
    let vectors: Value = serde_json::from_str(&vectors).unwrap();
    let cases = vectors["encrypted_fields"].as_array().unwrap().iter();
    let token = cases
        .filter_map(|case| case["stored"].as_str())
        .find(|text| text.starts_with("gAAAAA"))
        .unwrap();
    fixture
        .sql(&format!(
            "CREATE TABLE posthog_integration (id int PRIMARY KEY, sensitive_config text); \
             INSERT INTO posthog_integration VALUES (1, '{token}'), (2, 'X{}'), (3, '')",
            &token[1..]
        ))
        .await;
    let column = "secrets [posthog_integration.sensitive_config]";
    expect(
        &fixture.check().await,
        &[column, "do not start like encrypted ones", "(1)"],
    );
    // A list that is full says nothing about the rest.
    fixture
        .sql(&format!(
            "INSERT INTO posthog_integration SELECT n, '{token}' FROM generate_series(10, 5100) n"
        ))
        .await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    let open = open_questions(&run.report(), "secrets");
    assert!(open.contains("only the first 5000"), "{open}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_list_of_flags_is_an_open_question() {
    let fixture = Fixture::new("full_list").await;
    fixture
        .sql(
            "INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, created_at) \
             SELECT 1000 + n, 1, 'many-' || n, '', '{\"groups\": []}', true, now() \
             FROM generate_series(1, 20000) n",
        )
        .await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!(run.code, 1);
    let report = run.report();
    let open = report["sections"].as_array().unwrap().iter();
    let open: String = open.map(|s| s["unanswered"].to_string()).collect();
    assert!(open.contains("flags"), "{open}");
}

#[tokio::test(flavor = "multi_thread")]
async fn access_rules_that_look_like_nothing() {
    let fixture = Fixture::new("rules").await;
    fixture
        .sql(
            "DELETE FROM ee_accesscontrol; \
             INSERT INTO ee_accesscontrol VALUES \
             (gen_random_uuid(), 1, 'project', '1', 'member', NULL, NULL), \
             (gen_random_uuid(), 1, 'project', '2', 'none', NULL, NULL)",
        )
        .await;
    let report = fixture.check().await;
    expect(
        &report,
        &[
            "info access [environment 1]",
            "every member of the organisation",
        ],
    );
    // Closed is the one that the rule names, not the one that it is stored under.
    let stored = "is stored under another one";
    expect(&report, &["blocker access [environment 2]", stored]);
    expect_none(&report, &["access [environment 1]", stored]);
    expect(
        &report,
        &["blocker access [environment 2]", "is closed to members"],
    );
    // Nobody has ever asked user 2 to confirm their address.
    expect(
        &report,
        &["info users", "asked to confirm their address", "(1)"],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_requests_in_any_open_state() {
    let fixture = Fixture::new("requests").await;
    fixture
        .sql(
            "CREATE TABLE posthog_datadeletionrequest (id uuid PRIMARY KEY, status varchar(40)); \
             INSERT INTO posthog_datadeletionrequest SELECT gen_random_uuid(), status FROM unnest(ARRAY[\
             'pending', 'approved', 'in_progress', 'failed', 'completed', 'draft']) status",
        )
        .await;
    let item = "blocker deletes [posthog_datadeletionrequest]";
    expect(&fixture.check().await, &[item, "(4)"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn parts_of_a_count_add_up() {
    let fixture = Fixture::new("eight").await;
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         SELECT generateUUIDv4(number % 900), 'e', '{}', '2026-04-02 01:00:00', 1, toString(number % 300), now() \
         FROM numbers(1000)",
    );
    let source = connect(&fixture).await;
    let schema = ClickHouseSchema::read(&source.clickhouse).await.unwrap();
    let events = schema.data("events").unwrap();
    let sql = "SELECT DISTINCT _partition_id FROM sharded_events";
    let partitions = clickhouse(&fixture.name, sql);
    let batch = Batch {
        partitions: partitions.lines().map(str::to_owned).collect(),
        rows: 0,
    };
    let mut sums = BTreeSet::new();
    for parts in [1, 8] {
        let keys = count_keys_in(&source.clickhouse, events, &batch, parts);
        let keys = keys.await.unwrap();
        let sum = |value: fn(&app_migrate::check::events::Keys) -> i64| {
            keys.iter()
                .filter(|keys| keys.team == 1)
                .map(value)
                .sum::<i64>()
        };
        sums.insert((sum(|keys| keys.keys), sum(|keys| keys.rows)));
    }
    assert_eq!(sums.len(), 1, "{sums:?}");
    let rows = clickhouse(
        &fixture.name,
        "SELECT count() FROM sharded_events WHERE team_id = 1",
    );
    assert_eq!(sums.first().unwrap().1.to_string(), rows.trim());
}

#[tokio::test(flavor = "multi_thread")]
async fn days_with_late_events() {
    let fixture = Fixture::new("late").await;
    let source = connect(&fixture).await;
    let pages = EventPages {
        table: "sharded_events".into(),
        columns: "uuid".into(),
        size: 100,
        without: None,
    };
    let overlap = Duration::from_secs(0);
    let late = async |since: Option<&str>, overlap| {
        let days = pages.late_days(&source.clickhouse, "_timestamp", since, overlap);
        days.await.unwrap()
    };
    let first = late(None, overlap).await;
    let all: usize = first.days.len();
    let expected = clickhouse(
        &fixture.name,
        "SELECT uniqExact(team_id, toDate(timestamp)) FROM sharded_events",
    );
    assert_eq!(all.to_string(), expected.trim());
    assert_eq!(late(Some(&first.watermark), overlap).await.days, []);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    // From an app that was offline for a month.
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         VALUES (generateUUIDv4(), 'late', '{}', '2026-01-02 01:00:00', 2, 'a', now())",
    );
    let next = late(Some(&first.watermark), overlap).await;
    let days: Vec<_> = next
        .days
        .iter()
        .map(|day| (day.team, day.day.as_str(), day.events))
        .collect();
    assert_eq!(days, [(2, "2026-01-02", 1)]);
    assert!(next.watermark > first.watermark);
    // The overlap goes back behind it.
    let wide = late(None, Duration::from_secs(3600)).await;
    assert!(wide.watermark < first.watermark);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_conversion_makes_of_everything() {
    let fixture = Fixture::new("formats").await;
    fixture
        .sql(
            "INSERT INTO posthog_dashboarditem (id, team_id, short_id, query, saved, last_modified_at) VALUES \
             (601, 1, 'unknown', '{\"kind\": \"NobodyKnowsThisQuery\"}', true, now())",
        )
        .await;
    let report = fixture.check().await;
    let rows = table(&report, "insights", "What the conversion makes of them");
    let insights = rows.iter().find(|row| row[0] == "insights").unwrap();
    let sum: i64 = (1..=4).map(|n| insights[n].as_i64().unwrap()).sum();
    let live = section(&report, "insights")["facts"].as_array().unwrap();
    let live = live.iter().find(|fact| fact[0] == "insights").unwrap();
    assert_eq!(live[1], sum, "each insight is in one column: {insights}");
    let list = report["findings"].as_array().unwrap().iter();
    let parts = "Insights that lose a part, so that their numbers can be wrong";
    let parts = table(&report, "insights", parts);
    let part = parts.iter().find(|row| row[0] == 601).unwrap();
    assert_eq!(part[1], "(without a name)", "{part:?}");
    let hidden = list.filter(|f| f["reason"].as_str().unwrap().contains("will not show"));
    let hidden: Vec<String> = hidden.map(|f| f["item"].to_string()).collect();
    assert!(hidden.iter().any(|item| item.contains("601")), "{hidden:?}");
    let notes = table(&report, "insights", "Notes of the conversion");
    assert!(!notes.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn says_what_new_events_will_not_know_of_their_place() {
    let fixture = Fixture::new("places").await;
    expect_none(
        &fixture.check().await,
        &["warning events", "at the source will be missing here"],
    );
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id) \
         SELECT generateUUIDv4(), 'x', '{\"$geoip_country_code\": \"XX\", \
             \"$geoip_subdivision_1_code\": \"A\"}', now() - INTERVAL 1 DAY, 1, 'p'",
    );
    let mut fixture = fixture;
    // Another setting, so that no answer of the first check is used.
    fixture.set("MIGRATE_SOURCE_NAME", "places");
    let report = fixture.check().await;
    expect(
        &report,
        &["warning events [country, region code]", "no location file"],
    );
}
