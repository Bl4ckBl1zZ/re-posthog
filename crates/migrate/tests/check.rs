//! `migrate check` against real databases with the fixtures. See `common`.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Fixture, clickhouse, findings};
use serde_json::{Value, json};

fn has(list: &[String], parts: &[&str]) -> bool {
    list.iter()
        .any(|line| parts.iter().all(|part| line.contains(part)))
}

#[track_caller]
fn expect(list: &[String], wanted: &[&[&str]]) {
    for parts in wanted {
        assert!(
            has(list, parts),
            "no finding with {parts:?} in\n{}",
            list.join("\n")
        );
    }
}

fn section<'a>(report: &'a Value, id: &str) -> &'a Value {
    let sections = report["sections"].as_array().unwrap();
    sections.iter().find(|section| section["id"] == id).unwrap()
}

/// Rows of a table in a report.
fn table<'a>(report: &'a Value, id: &str, title: &str) -> &'a Vec<Value> {
    let tables = section(report, id)["tables"].as_array().unwrap();
    let table = tables.iter().find(|table| table["title"] == title);
    table.unwrap_or_else(|| panic!("no table {title}"))["rows"]
        .as_array()
        .unwrap()
}

fn fact<'a>(report: &'a Value, id: &str, name: &str) -> &'a Value {
    let facts = section(report, id)["facts"].as_array().unwrap();
    &facts
        .iter()
        .find(|fact| fact[0] == name)
        .unwrap_or_else(|| panic!("no fact {name}"))[1]
}

fn skipped(report: &Value, entity: &str, reason: &str) -> i64 {
    let list = report["skipped"].as_array().unwrap().iter();
    let list = list.filter(|s| s["entity"] == entity && s["reason"] == reason);
    list.map(|s| s["count"].as_i64().unwrap()).sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn finds_everything_in_the_fixtures() {
    let fixture = Fixture::new("all").await;
    renew_recordings(&fixture).await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    let report = run.report();
    let found = findings(&report);
    for section in report["sections"].as_array().unwrap() {
        assert_eq!(section["unanswered"], json!([]), "{}", section["id"]);
    }
    assert_eq!(
        (run.code, &report["result"]),
        (4, &json!("blocked")),
        "{}",
        found.join("\n")
    );
    expect(
        &found,
        &[
            // Access: a role and a read-only dashboard.
            &["warning access [environment 2]", "roles give access"],
            &["blocker access [environment 1, single dashboard, viewer]"],
            &["blocker users [users 2, 5]", "e-mail"],
            &["blocker flags [7]", "version 2", "does not evaluate"],
            &["blocker files [pinned recordings]", "(1)"],
            &["blocker cohorts [5]", "cannot be converted"],
            &["blocker recordings", "in none of the stores", "(1)"],
            &[
                "warning projects [project 1]",
                "several environments",
                "(2)",
            ],
            &[
                "warning users [users 3]",
                "an administrator makes a link",
                "(1)",
            ],
            &["warning schema [posthog_team.fork_only_setting]", "(1)"],
            &[
                "warning persons [posthog_person]",
                "more than one person",
                "(1)",
            ],
            &["warning insights [LifecycleQuery]", "(1)"],
            &["warning flags [2]", "oldest form"],
            &["warning flags [posthog_scheduledchange]", "(1)"],
            &["info products [AI]", "all that it has here is copied"],
            &["warning organisations", "being deleted", "(1)"],
            &["warning events [environment 4]", "no longer exists", "(3)"],
            &["info events", "before 2010", "(2)"],
            &["info events", "wraps around", "(2)"],
            // Two of them: one is cut off, one holds half a surrogate pair. Only the last
            // day of a month is read, so the number for the whole month is an estimate.
            &["info events", "not valid JSON", "an estimate", "(3)"],
            &["info events", "share their uuid", "(2)"],
            &[
                "info deletes [persons]",
                "only by a merge after the request",
                "(1)",
            ],
            &["info schema [django_migrations]"],
        ],
    );
    // The new uuid of a fork column with nothing in it is no reason to warn.
    assert!(!has(&found, &["fork_only_column"]));

    // The deletes of page 1.9: two by person and one by a merge before the request, one by
    // event, two of the list. What arrived later or was taken back is copied.
    assert_eq!(skipped(&report, "events", "their person was deleted"), 3);
    assert_eq!(skipped(&report, "events", "deleted one by one"), 1);
    assert_eq!(
        skipped(&report, "events", "deleted with adhoc_events_deletion"),
        2
    );
    assert_eq!(
        skipped(&report, "events", "their environment is being deleted"),
        1
    );
    assert_eq!(
        skipped(&report, "events", "older versions of the same event"),
        1
    );
    assert_eq!(skipped(&report, "recordings", "deleted at the source"), 1);
    assert_eq!(skipped(&report, "persons", "deleted at the source"), 1);
    assert_eq!(
        skipped(&report, "distinct ids", "they belong to no person"),
        1
    );
    assert_eq!(
        skipped(
            &report,
            "insights",
            "never saved and on no dashboard (old history)"
        ),
        1
    );

    assert_eq!(
        fact(&report, "secrets", "SECRET_KEY and fallbacks given"),
        2
    );
    let secrets = table(&report, "secrets", "Encrypted values");
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[0][5], 0, "nothing fails to open");
    let members = table(&report, "persons", "Members of static cohorts");
    assert_eq!(members[0], json!([3, 2, 2, 3]));
}

/// The fixtures are from October 2025, so by now they are past their retention.
async fn renew_recordings(fixture: &Fixture) {
    clickhouse(
        &fixture.name,
        "SYSTEM START MERGES sharded_session_replay_events; \
         ALTER TABLE sharded_session_replay_events UPDATE retention_period_days = 36500 \
         WHERE retention_period_days IS NOT NULL SETTINGS mutations_sync = 2",
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn looks_blocks_up_in_every_store() {
    let fixture = Fixture::new("blocks").await;
    renew_recordings(&fixture).await;
    let report = fixture.check().await;
    // aa only in MinIO (2 blocks), bb whole only there, cc only in SeaweedFS, dd nowhere.
    let rows = table(&report, "recordings", "Where the referenced blocks are");
    assert_eq!(rows[0], json!(["seaweedfs", 1, "20.0 %", 1, "20.0 %"]));
    assert_eq!(rows[1], json!(["minio", 3, "60.0 %", 3, "60.0 %"]));
    assert_eq!(rows[2][1], 1);
    assert_eq!(
        fact(&report, "recordings", "blocks fetched and decoded (sample)"),
        3
    );
    assert_eq!(
        fact(
            &report,
            "recordings",
            "sessions with files in the format v1"
        ),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_nothing_to_the_source() {
    let mut fixture = Fixture::new("readonly").await;
    // Not 2: the log only names what differs from the default, which is the number of CPUs.
    fixture.set("MIGRATE_MAX_THREADS", "1");
    let before = contents(&fixture).await;
    // The log also holds the queries of earlier runs of this test.
    let start = clickhouse(&fixture.name, "SELECT toUnixTimestamp64Micro(now64(6))");
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 4, "{}{}", run.said, run.out);
    assert_eq!(contents(&fixture).await, before);

    // The login may write, so only the tool itself keeps the source as it is.
    let writable: bool =
        sqlx::query_scalar("SELECT has_table_privilege('posthog_person', 'DELETE')")
            .fetch_one(&fixture.postgres)
            .await
            .unwrap();
    assert!(writable);
    let queries = clickhouse(
        &fixture.name,
        &format!(
            "SYSTEM FLUSH LOGS; SELECT count() > 50, countIf(query_kind != 'Select'), \
         countIf(Settings['readonly'] != '2'), countIf(Settings['max_threads'] != '1'), \
         sum(written_rows) FROM system.query_log \
         WHERE log_comment = 'migrate (read only)' AND current_database = currentDatabase() \
         AND event_time_microseconds >= fromUnixTimestamp64Micro({})",
            start.trim()
        ),
    );
    assert_eq!(queries, "1\t0\t0\t0\t0\n");
}

/// Every row of every table, and the write counters of Postgres.
async fn contents(fixture: &Fixture) -> Vec<String> {
    let mut out = Vec::new();
    let tables: Vec<(String, bool)> = sqlx::query_as(
        "SELECT relname::text, relkind = 'S' FROM pg_class c JOIN pg_namespace n ON n.oid = relnamespace \
         WHERE relkind IN ('r', 'S') AND nspname NOT IN ('pg_catalog', 'information_schema') \
         AND nspname NOT LIKE 'pg_%' ORDER BY 1",
    )
    .fetch_all(&fixture.postgres)
    .await
    .unwrap();
    assert!(tables.len() > 30, "{}", tables.len());
    for (table, sequence) in tables {
        let row = if sequence { "last_value" } else { "t" };
        let sql = format!(
            "SELECT count(*) || ' ' || coalesce(md5(string_agg({row}::text, '|' ORDER BY {row}::text)), '') FROM \"{table}\" t"
        );
        let sum: String = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_one(&fixture.postgres)
            .await
            .unwrap();
        out.push(format!("{table} {sum}"));
    }
    let writes: i64 = sqlx::query_scalar(
        "SELECT (sum(n_tup_ins + n_tup_upd + n_tup_del))::bigint FROM pg_stat_user_tables",
    )
    .fetch_one(&fixture.postgres)
    .await
    .unwrap();
    out.push(format!("writes {writes}"));
    let parts = "SELECT table, name, rows, hash_of_all_files FROM system.parts \
                 WHERE active AND database = currentDatabase() ORDER BY ALL; \
                 SELECT name, create_table_query FROM system.tables \
                 WHERE database = currentDatabase() ORDER BY name;";
    out.push(clickhouse(&fixture.name, parts));
    out
}

/// Everything secret or personal in the fixtures.
fn fixture_secrets() -> Vec<String> {
    fn collect(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| collect(item, out)),
            Value::Object(map) => map.values().for_each(|item| collect(item, out)),
            _ => {}
        }
    }
    let file = std::fs::read_to_string(common::root().join("secrets/vectors.json")).unwrap();
    let vectors: Value = serde_json::from_str(&file).unwrap();
    let mut out = Vec::new();
    for value in vectors["env"].as_object().unwrap().values() {
        out.extend(value.as_str().unwrap().split(',').map(str::to_owned));
    }
    for list in ["encrypted_fields", "flag_payloads"] {
        for case in vectors[list].as_array().unwrap() {
            collect(&case["stored"], &mut out);
            collect(&case["plain"], &mut out);
        }
    }
    for case in vectors["passwords"].as_array().unwrap() {
        collect(&case["password"], &mut out);
        collect(&case["hash"], &mut out);
    }
    for case in vectors["api_keys"].as_array().unwrap() {
        out.push(case["body"].as_str().unwrap().into());
        out.push(case["stored"].as_str().unwrap().into());
    }
    out.push(vectors["totp"]["key_hex"].as_str().unwrap().into());
    let sql = std::fs::read_to_string(common::root().join("postgres/data.sql")).unwrap();
    let words = sql.split(|c: char| c.is_whitespace() || "'\",()".contains(c));
    out.extend(
        words
            .filter(|word| {
                let address = word.contains('@') && word.contains(".test");
                address || word.starts_with("Fixture") || word.starts_with("OldFixture")
            })
            .map(str::to_owned),
    );
    out.extend([
        common::PASSWORD.into(),
        "dGFyZ2V0LWtleS10aGF0LWlzLW5vdC10aGUtb2xkLTE=".into(),
    ]);
    // Short ones such as "x" or "abc" are in every text.
    out.retain(|secret| secret.len() > 6);
    out.sort();
    out.dedup();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn shows_no_secret_anywhere() {
    let secrets = fixture_secrets();
    assert!(secrets.len() > 50, "{}", secrets.len());
    let mut fixture = Fixture::new("secrets").await;
    // Encrypted values with keys that are known, old, nested, and lost.
    let vectors = std::fs::read_to_string(common::root().join("secrets/vectors.json")).unwrap();
    let vectors: Value = serde_json::from_str(&vectors).unwrap();
    fixture
        .sql("CREATE TABLE posthog_integration (id int PRIMARY KEY, sensitive_config jsonb)")
        .await;
    for (n, case) in vectors["encrypted_fields"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        sqlx::query("INSERT INTO posthog_integration VALUES ($1, $2)")
            .bind(i32::try_from(n).unwrap())
            .bind(&case["stored"])
            .execute(&fixture.postgres)
            .await
            .unwrap();
    }
    let mut outputs = Vec::new();
    for format in ["text", "json"] {
        let run = fixture.run(&["check", "--format", format]).await;
        outputs.extend([run.out, run.said]);
    }
    assert!(
        outputs[0].contains("posthog_integration.sensitive_config, ids that do not open: 6"),
        "{}",
        outputs[0]
    );
    outputs.push(fixture.run(&["findings"]).await.out);
    outputs.push(fixture.run(&["--help"]).await.out);
    // What the target keeps.
    let kept: Vec<String> = sqlx::query_scalar(
        "SELECT u::text FROM migration_units u UNION ALL SELECT f::text FROM migration_findings f",
    )
    .fetch_all(&fixture.target)
    .await
    .unwrap();
    assert!(kept.len() > 30);
    outputs.extend(kept);
    // Errors: wrong logins, wrong addresses, broken data, wrong arguments.
    let good = fixture.environment.clone();
    let wrong = [
        (
            "MIGRATE_SOURCE_POSTGRES_URL",
            format!(
                "postgres://posthog:{}@127.0.0.1:{}/none",
                common::PASSWORD,
                common::pg_port()
            ),
        ),
        (
            "MIGRATE_SOURCE_POSTGRES_URL",
            format!("postgres://posthog:{}@127.0.0.1:1/x", common::PASSWORD),
        ),
        ("MIGRATE_SOURCE_CLICKHOUSE_USER", "nobody".into()),
        ("MIGRATE_SOURCE_CLICKHOUSE_DATABASE", "none".into()),
        (
            "MIGRATE_SOURCE_CLICKHOUSE_URL",
            format!("http://posthog:{}@127.0.0.1:1", common::PASSWORD),
        ),
        (
            "MIGRATE_SOURCE_STORE_1_ENDPOINT",
            "http://127.0.0.1:1".into(),
        ),
        (
            "DATABASE_URL",
            format!("postgres://dev:{}@127.0.0.1:1/x", common::PASSWORD),
        ),
    ];
    for (name, value) in wrong {
        fixture.set(name, &value);
        let run = fixture.run(&["check", "--fresh"]).await;
        assert!(matches!(run.code, 1 | 2 | 4), "{name}: {}", run.code);
        assert!(!run.said.is_empty());
        outputs.extend([run.out, run.said]);
        fixture.environment = good.clone();
    }
    let run = fixture
        .run(&["check", "--password", common::PASSWORD])
        .await;
    assert_eq!(run.code, 2);
    for output in &outputs {
        for secret in &secrets {
            // The refused argument is the user's own text.
            assert!(
                !output.contains(secret.as_str()),
                "{secret} is in\n{output}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn goes_on_after_an_interruption() {
    let fixture = Fixture::new("resume").await;
    let whole = fixture.check().await;
    // Cut at several places, each time going on from there.
    for stop in ["Encrypted values", "Deletes that", "Cohorts and"] {
        let run = fixture
            .run_until(&["check"], move |line| line.contains(stop))
            .await;
        assert_eq!(run.code, 5, "{}", run.said);
        assert!(run.out.is_empty());
        assert!(run.said.contains("run the same command again"));
    }
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert!(
        run.said
            .contains("that was interrupted; what it has answered is from then")
    );
    assert!(!run.said.contains("Encrypted values"), "{}", run.said);
    assert!(run.said.contains("Cohorts and actions"), "{}", run.said);
    let resumed = run.report();
    assert_eq!(findings(&resumed), findings(&whole));
    assert_eq!(resumed["skipped"], whole["skipped"]);
    // A finished run is not gone on with.
    let run = fixture.run(&["check"]).await;
    assert!(run.said.contains("[1/"), "{}", run.said);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_or_missing_keys_are_noticed() {
    let mut fixture = Fixture::new("keys").await;
    let payload = [
        "blocker secrets [posthog_featureflag.filters.payloads]",
        "no given key opens",
    ];
    assert!(!has(&findings(&fixture.check().await), &payload));
    fixture.set("MIGRATE_SOURCE_FLAGS_SECRET_KEYS", "not-the-right-key");
    let report = fixture.check().await;
    expect(&findings(&report), &[&payload]);
    assert_eq!(
        fact(&report, "secrets", "flags whose payload does not open"),
        "4"
    );
    let keys = [
        "SECRET_KEY",
        "SECRET_KEY_FALLBACKS",
        "ENCRYPTION_SALT_KEYS",
        "SALT_KEY",
        "FLAGS_SECRET_KEYS",
    ];
    for name in keys {
        fixture.unset(&format!("MIGRATE_SOURCE_{name}"));
    }
    expect(&findings(&fixture.check().await), &[&payload]);
}

#[tokio::test(flavor = "multi_thread")]
async fn accepted_findings_stop_no_more() {
    let fixture = Fixture::new("accept").await;
    let report = fixture.check().await;
    let ids = |report: &Value| -> Vec<String> {
        let list = report["findings"].as_array().unwrap().iter();
        let open = list.filter(|f| f["severity"] == "blocker" && f["accepted_at"].is_null());
        open.map(|f| f["id"].to_string()).collect()
    };
    let blockers = ids(&report);
    let args = [&["accept".to_owned()][..], &blockers].concat();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(fixture.run(&args).await.code, 0);
    assert_eq!(fixture.run(&["accept", "999999"]).await.code, 2);
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!((run.code, ids(&run.report())), (3, vec![]));
    // More than what was accepted asks again.
    fixture
        .sql("INSERT INTO posthog_user (id, uuid, email, password, first_name, is_active, date_joined) \
              VALUES (6, gen_random_uuid(), 'MEMBER@example.test', '!', '', true, now()); \
              INSERT INTO ee_accesscontrol VALUES (gen_random_uuid(), 1, 'dashboard', '2', 'viewer', NULL, NULL)")
        .await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    assert_eq!((run.code, ids(&run.report()).len()), (4, 2));
}

/// What every PostHog has must not make a warning in every migration.
#[tokio::test(flavor = "multi_thread")]
async fn what_posthog_fills_by_itself_is_no_warning() {
    let fixture = Fixture::new("by_itself").await;
    fixture
        .sql(
            "CREATE TABLE posthog_hogfunctiontemplate (id int); \
             INSERT INTO posthog_hogfunctiontemplate VALUES (1); \
             CREATE TABLE posthog_filesystem (id int, type text); \
             INSERT INTO posthog_filesystem VALUES (1, 'insight'), (2, 'folder'), (3, 'dashboard'); \
             UPDATE posthog_person SET last_seen_at = now()",
        )
        .await;
    let report = fixture.run(&["check", "--format", "json"]).await.report();
    let list = report["findings"].as_array().unwrap().iter();
    let list = list.map(|one| format!("{} {} {}", one["severity"], one["item"], one["count"]));
    let list: Vec<String> = list.collect();
    for wanted in [
        "\"info\" \"posthog_hogfunctiontemplate\" 1",
        "\"warning\" \"posthog_filesystem\" 1",
        "\"info\" \"posthog_person.last_seen_at\" 1",
    ] {
        assert!(list.iter().any(|one| one == wanted), "{wanted}: {list:#?}");
    }
}

/// They must not hide in the long list of tables that we do not know.
#[tokio::test(flavor = "multi_thread")]
async fn rules_that_stay_behind_have_a_name() {
    let fixture = Fixture::new("rules_behind").await;
    let make = "CREATE TABLE posthog_approvalpolicy (id int, enabled boolean NOT NULL); \
                INSERT INTO posthog_approvalpolicy VALUES (1, false); \
                CREATE TABLE posthog_eventfilterpipelineoverride (id int); \
                INSERT INTO posthog_eventfilterpipelineoverride VALUES (1); \
                CREATE TABLE posthog_messagesuppression (id int); \
                CREATE TABLE posthog_teameventsretentionconfig (team_id int, months smallint); \
                INSERT INTO posthog_teameventsretentionconfig VALUES (1, NULL), (2, 12); \
                CREATE TABLE posthog_organizationeventsretentionconfig (organization_id uuid, months smallint); \
                INSERT INTO posthog_organizationeventsretentionconfig VALUES (gen_random_uuid(), NULL); \
                CREATE TABLE feature_flags_teamfeatureflagpolicyconfig \
                    (team_id int, require_tags boolean, allowed_hosts text[]); \
                INSERT INTO feature_flags_teamfeatureflagpolicyconfig VALUES (1, false, '{}')";
    fixture.sql(make).await;
    let found = async || {
        let report = fixture.run(&["check", "--format", "json"]).await.report();
        let list = report["findings"].as_array().unwrap().clone();
        let of = list.into_iter().filter_map(|one| {
            let item = one["item"].as_str()?.to_owned();
            let names = [
                "approvalpolicy",
                "eventfilter",
                "suppression",
                "retention",
                "flagpolicy",
            ];
            let is_one = names.iter().any(|name| item.contains(name));
            is_one.then(|| format!("{} {item}", one["severity"].as_str().unwrap()))
        });
        of.collect::<std::collections::BTreeSet<_>>()
    };
    let mut wanted = std::collections::BTreeSet::from([
        "warning posthog_eventfilterpipelineoverride".to_owned(),
        "warning posthog_teameventsretentionconfig".to_owned(),
    ]);
    assert_eq!(found().await, wanted, "one that is off changes nothing");
    fixture
        .sql("INSERT INTO posthog_approvalpolicy VALUES (2, true)")
        .await;
    wanted.insert("blocker posthog_approvalpolicy".into());
    assert_eq!(found().await, wanted);
}

#[tokio::test(flavor = "multi_thread")]
async fn products_in_use_stop() {
    let fixture = Fixture::new("products").await;
    clickhouse(
        &fixture.name,
        "CREATE TABLE logs34 (uuid String, team_id Int32, timestamp DateTime64(6), observed_timestamp \
         DateTime64(6), body String, original_expiry_timestamp DateTime64(6)) ENGINE = MergeTree ORDER BY team_id; \
         INSERT INTO logs34 SELECT 'a', 1, now64(), now64(), 'secret log text', now64() + INTERVAL 14 DAY FROM numbers(3); \
         CREATE TABLE trace_spans (team_id Int32, timestamp DateTime64(6), original_expiry_timestamp DateTime64(6)) \
         ENGINE = MergeTree ORDER BY team_id; \
         INSERT INTO trace_spans SELECT 1, now64() - INTERVAL 10 DAY, now64() + INTERVAL 4 DAY; \
         INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         VALUES (generateUUIDv4(), '$exception', '{}', now(), 1, 'alice', now());",
    );
    fixture
        .sql("CREATE TABLE posthog_hogfunction (id uuid PRIMARY KEY, team_id int, name text, type text, enabled bool, \
              deleted bool, template_id text, encrypted_inputs text, updated_at timestamptz); \
              INSERT INTO posthog_hogfunction VALUES (gen_random_uuid(), 1, 'a', 'transformation', true, false, NULL, NULL, now()), \
              (gen_random_uuid(), 1, 'b', 'transformation', true, false, 'template-geoip', NULL, now()), \
              (gen_random_uuid(), 1, 'c', 'destination', true, false, NULL, NULL, now()), \
              (gen_random_uuid(), 1, 'd', 'destination', false, false, NULL, NULL, now()); \
              CREATE TABLE posthog_datadeletionrequest (id uuid PRIMARY KEY, status varchar(40)); \
              INSERT INTO posthog_datadeletionrequest VALUES (gen_random_uuid(), 'pending'), (gen_random_uuid(), 'completed'); \
              INSERT INTO posthog_asyncdeletion VALUES (90, 2, 1, 'acme', now(), NULL)")
        .await;
    let report = fixture.check().await;
    expect(
        &findings(&report),
        &[
            &["warning products [logs]", "migrate copy --logs", "(3)"],
            &["warning products [traces]", "migrate copy --logs", "(1)"],
            &["warning transformations", "(1)"],
            &["warning destinations [own code]", "no template", "(1)"],
            &["blocker deletes [posthog_datadeletionrequest]", "(1)"],
            &["warning deletes [posthog_asyncdeletion]", "groups", "(1)"],
        ],
    );
    assert!(!report.to_string().contains("secret log text"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_source_is_left_alone() {
    let mut fixture = Fixture::new("busy").await;
    fixture.set("MIGRATE_MAX_LOAD", "0.0000001");
    fixture.set("MIGRATE_MAX_PAUSE_MINUTES", "0");
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 1);
    assert!(
        run.said.contains("the source is busy") && run.said.contains("too busy"),
        "{}",
        run.said
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_source_is_never_taken_for_the_target() {
    let mut fixture = Fixture::new("target").await;
    let before = contents(&fixture).await;
    // Another address of the same database, so only its content gives it away.
    let url = format!(
        "postgresql://posthog:{}@localhost:{}/{}",
        common::PASSWORD,
        common::pg_port(),
        fixture.name
    );
    fixture.set("DATABASE_URL", &url);
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 2);
    assert!(run.said.contains("looks like the source"), "{}", run.said);
    assert_eq!(contents(&fixture).await, before);
    // Without a target it is a first look, and says that nothing is saved.
    fixture
        .environment
        .retain(|(name, _)| name.starts_with("MIGRATE_"));
    let run = fixture.run(&["check"]).await;
    assert_eq!(run.code, 4);
    assert!(run.said.contains("nothing is saved"));
}

/// Everything can be asked of the tables that a real PostHog has, and nothing of them is
/// strange.
#[tokio::test(flavor = "multi_thread")]
async fn the_tables_of_a_real_posthog() {
    let fixture = Fixture::real("real_tables").await;
    fixture
        .sql(
            "INSERT INTO posthog_experiment (id, name, filters, start_date, end_date, created_at, \
               updated_at, archived, type, feature_flag_id, team_id, only_count_matured_users) \
             SELECT n, 'x', '{}', now(), CASE n WHEN 902 THEN now() END, now(), now(), false, \
               CASE n WHEN 903 THEN 'product' ELSE 'web' END, 1, 1, false \
             FROM generate_series(901, 903) n",
        )
        .await;
    let report = fixture.check().await;
    let found = findings(&report);
    let about = |found: &&String| {
        found.contains("could not be checked") || found.contains(" schema [sharded_events")
    };
    let odd: Vec<&String> = found.iter().filter(about).collect();
    assert!(odd.is_empty(), "{odd:#?}");
    expect(
        &found,
        &[&[
            "warning experiments [web]",
            "change pages without code",
            "(1)",
        ]],
    );
    // Also what there is none of.
    let seen = table(&report, "others", "What visitors of your apps can notice");
    assert_eq!(seen.len(), 6, "{seen:?}");
    assert!(
        seen.contains(&json!(["running web experiments without code", 1])),
        "{seen:?}"
    );
}

fn counts(report: &Value) -> String {
    let report = serde_json::from_value(report.clone()).unwrap();
    app_migrate::counts::text(&report)
}

/// All that people have typed at the source, and all addresses and keys.
const TYPED: &str = "SELECT DISTINCT text FROM (
    SELECT name FROM posthog_organization UNION ALL SELECT name FROM posthog_project
    UNION ALL SELECT name FROM posthog_team UNION ALL SELECT api_token FROM posthog_team
    UNION ALL SELECT email FROM posthog_user UNION ALL SELECT first_name FROM posthog_user
    UNION ALL SELECT key FROM posthog_featureflag UNION ALL SELECT name FROM posthog_featureflag
    UNION ALL SELECT name FROM posthog_cohort UNION ALL SELECT name FROM posthog_dashboard
    UNION ALL SELECT name FROM posthog_dashboarditem UNION ALL SELECT name FROM posthog_action
    UNION ALL SELECT name FROM posthog_eventdefinition
    UNION ALL SELECT name FROM posthog_propertydefinition WHERE name !~ '^\\$'
    UNION ALL SELECT label FROM posthog_personalapikey
    UNION ALL SELECT distinct_id FROM posthog_persondistinctid
    UNION ALL SELECT uuid::text FROM posthog_person
    UNION ALL SELECT id::text FROM posthog_organization
) typed (text) WHERE length(text) > 5
    -- These cohorts have words of ours as names.
    AND text NOT IN ('current', 'oldest', 'groups', 'Member')";

#[tokio::test(flavor = "multi_thread")]
async fn the_counts_name_nobody_and_nothing() {
    let fixture = Fixture::new("counts").await;
    let run = fixture.run(&["check", "--format", "json"]).await;
    let report = run.report();
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), &run.out).unwrap();
    let path = file.path().to_str().unwrap();

    let full = fixture.run(&["report", path]).await;
    assert_eq!(full.code, 0, "{}", full.said);
    assert!(full.out.contains("STOP: solve or accept these"));
    let shown = fixture.run(&["report", path, "--counts"]).await;
    assert_eq!((shown.code, &shown.out), (0, &counts(&report)));

    let typed: Vec<String> = sqlx::query_scalar(TYPED)
        .fetch_all(&fixture.postgres)
        .await
        .unwrap();
    assert!(typed.len() > 50, "{}", typed.len());
    let told: Vec<&String> = typed
        .iter()
        .filter(|text| shown.out.contains(*text))
        .collect();
    assert_eq!(told, Vec::<&String>::new(), "{}", shown.out);

    // And it still says what it is about.
    // The facts and tables below can be a list of ids.
    let findings = shown.out.split("\n== ").next().unwrap();
    let empty: Vec<&str> = findings
        .lines()
        .filter(|line| line.ends_with(": …"))
        .collect();
    assert_eq!(empty, Vec::<&str>::new(), "{}", shown.out);
    for text in [
        "roles give access",
        "cannot be converted",
        "in none of the stores",
    ] {
        assert!(shown.out.contains(text), "{text}\n{}", shown.out);
    }
}

/// The texts of this table are not in our source, but in a file for the page.
#[test]
fn lost_looks_are_named_in_the_counts() {
    let looks: Value = serde_json::from_str(include_str!(
        "../../../web/src/features/insights/lost-looks.json"
    ))
    .unwrap();
    let rows = looks.as_object().unwrap().iter().flat_map(|(owner, keys)| {
        let keys = keys.as_object().unwrap().iter();
        keys.map(move |(key, look)| (look["what"].clone(), json!(format!("{owner}.{key}"))))
    });
    let rows: Vec<Value> = rows
        .map(|(what, key)| json!(["insights", what, key, 3, "41, 42"]))
        .collect();
    let report = json!({
        "format": 1, "tool": "", "step": "check", "source": "",
        "started_at": "2026-10-13T10:00:00Z", "finished_at": "2026-10-13T10:00:09Z",
        "paused_seconds": 0, "result": "warnings", "exit_code": 3, "skipped": [], "findings": [],
        "sections": [{
            "id": "x", "title": "Insights and dashboards", "seconds": 0.1, "skipped": [],
            "findings": [], "facts": [], "unanswered": [],
            "tables": [{"title": "Lost looks and settings", "columns": ["what"], "rows": rows,
                "more": 0}],
        }],
    });
    let shown = counts(&report);
    assert!(
        !rows.is_empty() && shown.contains("Lost looks and settings"),
        "{shown}"
    );
    for row in &rows {
        let line = format!(
            "insights | {} | {} | 3 | …",
            row[1].as_str().unwrap(),
            row[2].as_str().unwrap()
        );
        assert!(shown.contains(&line), "{line} is not in\n{shown}");
    }
}

#[test]
fn ids_that_are_numbers_are_hidden_in_the_counts() {
    for column in ["id", "environment", "insight", "cohort", "flag", "rows"] {
        let report = json!({
            "format": 1, "tool": "", "step": "check", "source": "",
            "started_at": "2026-10-13T10:00:00Z", "finished_at": "2026-10-13T10:00:09Z",
            "paused_seconds": 0, "result": "warnings", "exit_code": 3, "skipped": [], "findings": [],
            "sections": [{
                "id": "x", "title": "Events", "seconds": 0.1, "skipped": [],
                "findings": [], "facts": [], "unanswered": [],
                "tables": [{"title": "Events", "columns": [column, "rows"],
                    "rows": [[48151, 62342]], "more": 0}],
            }],
        });
        let shown = counts(&report);
        assert_eq!(
            shown.contains("48151"),
            column == "rows",
            "{column}\n{shown}"
        );
        assert!(shown.contains("62342"), "{column}\n{shown}");
    }
}

#[test]
fn whatever_stands_in_a_report_is_hidden_in_the_counts() {
    let secrets = [
        "Jane Doe",
        "jane@acme.test",
        "10.2.3.4",
        "phc_acmeacme",
        "acme-pricing",
        "relation \"acme\" does not exist",
        "SELECT acme",
    ];
    for secret in secrets {
        let finding = json!({
            "id": 7, "step": "check", "severity": "warning", "entity": "tables", "item": secret,
            "reason": format!("there are {secret} or more; the rest was not looked at"),
            "count": 3, "accepted_at": null,
        });
        let report = json!({
            "format": 1, "tool": secret, "step": "check", "source": secret,
            "started_at": "2026-10-13T10:00:00Z", "finished_at": "2026-10-13T10:00:09Z",
            "paused_seconds": 0, "result": "blocked", "exit_code": 4,
            "skipped": [{"entity": secret, "reason": secret, "count": 1}],
            "findings": [finding],
            "sections": [{
                "id": "x", "title": secret, "seconds": 0.1, "skipped": [], "findings": [],
                "facts": [[secret, secret], ["flags", 12], [secret, [secret]], ["users", {"a": secret}],
                    ["ClickHouse version", "24.8.1.2"], ["disk space needed, about", "12.3 GB"]],
                "tables": [{"title": secret, "columns": [secret], "rows": [[secret], [5]], "more": 0}],
                "unanswered": [{"question": secret, "problem": secret}],
            }],
        });
        let shown = counts(&report);
        for part in secret
            .split([' ', '"'])
            .filter(|part| !["", "does", "not", "SELECT"].contains(part))
        {
            assert!(!shown.contains(part), "{part} of {secret} in\n{shown}");
        }
        for text in [
            "BLOCKED",
            "3  tables [",
            "or more; the rest was not looked at",
            "flags: 12",
            "24.8.1.2",
            "12.3 GB",
        ] {
            assert!(shown.contains(text), "{text} is not in\n{shown}");
        }
    }
}
