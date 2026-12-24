//! `migrate copy` and `migrate verify` from a source in real databases to a target in the
//! lane's databases. All data is made up.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use app_core::clickhouse::{self as target, ClickHouse};
use app_core::config::Hidden;
use app_ingest::import::OldEvent;
use common::{Fixture, clickhouse, findings, root};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

/// As in the program, for the tests that measure memory.
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// Their ids differ from those of the source.
const ONE: i64 = 11;
const TWO: i64 = 12;

struct History {
    fixture: Fixture,
    target: ClickHouse,
    admin: ClickHouse,
    files: tempfile::TempDir,
}

fn client(database: &str) -> ClickHouse {
    let get = |name: &str| std::env::var(name).unwrap();
    ClickHouse::new(target::Config {
        url: get("CLICKHOUSE_URL"),
        database: database.into(),
        user: get("CLICKHOUSE_USER"),
        password: Hidden(get("CLICKHOUSE_PASSWORD")),
        read_only: false,
    })
    .unwrap()
}

impl History {
    /// With the environments that `migrate copy` would bring.
    async fn new(name: &str) -> Self {
        let history = Self::empty(name).await;
        let sql = format!(
            "INSERT INTO organizations (id, name, slug) \
             VALUES ('00000000-0000-0000-0000-000000000001', 'Test', 'test'); \
             INSERT INTO projects (id, organization_id, name) \
             VALUES (1, '00000000-0000-0000-0000-000000000001', 'Test'); \
             INSERT INTO teams (id, project_id, name, api_token) VALUES \
             ({ONE}, 1, 'One', 'phc_' || 'FixtureProjectTokenOne'), \
             ({TWO}, 1, 'Two', 'OldFixtureTokenWithoutAnyPrefixAtAll000000')"
        );
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&history.fixture.target)
            .await
            .unwrap();
        history
    }

    async fn empty(name: &str) -> Self {
        let mut fixture = Fixture::new(name).await;
        let database = format!("migrate_{}", fixture.name);
        let admin = client(&std::env::var("CLICKHOUSE_DATABASE").unwrap());
        for sql in [
            format!("DROP DATABASE IF EXISTS {database} SYNC"),
            format!("CREATE DATABASE {database}"),
        ] {
            admin.statement(sql).execute().await.unwrap();
        }
        let target = client(&database);
        app_core::schema::migrate_clickhouse(&fixture.target, &target)
            .await
            .unwrap();
        fixture.set("CLICKHOUSE_DATABASE", &database);
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        fixture.set("SECRET_KEY", key);
        let files = tempfile::tempdir().unwrap();
        fixture.set("DATA_DIR", files.path().to_str().unwrap());
        Self {
            fixture,
            target,
            admin,
            files,
        }
    }

    async fn end(self) {
        let database = self.fixture.get("CLICKHOUSE_DATABASE").to_owned();
        let sql = format!("DROP DATABASE IF EXISTS {database} SYNC");
        self.admin.statement(sql).execute().await.unwrap();
    }

    /// Changes the source.
    fn source(&self, sql: &str) {
        clickhouse(&self.fixture.name, sql);
    }

    async fn sql(&self, sql: &str) {
        self.target.statement(sql).execute().await.unwrap();
    }

    async fn rows<T: serde::de::DeserializeOwned>(&self, sql: &str) -> Vec<T> {
        self.target.statement(sql).rows().await.unwrap()
    }

    async fn report(&self, args: &[&str]) -> (u8, Value) {
        let run = self
            .fixture
            .run(&[args, &["--format", "json"]].concat())
            .await;
        (run.code, run.report())
    }

    /// The last three characters of the uuids of copied events.
    async fn copied(&self, team: i64) -> BTreeSet<String> {
        #[derive(Deserialize)]
        struct Row {
            id: String,
        }
        let sql = format!(
            "SELECT DISTINCT right(toString(uuid), 3) AS id FROM events FINAL \
             WHERE team_id = {team} AND version = 0"
        );
        let rows: Vec<Row> = self.rows(&sql).await;
        rows.into_iter().map(|row| row.id).collect()
    }

    /// A recording at the source that was stored just now. Its window is `win-9`.
    fn recording_of_now(&mut self) -> tempfile::TempDir {
        let store = tempfile::tempdir().unwrap();
        let folder = "posthog/session_recordings/30d";
        std::fs::create_dir_all(store.path().join(folder)).unwrap();
        let name = format!("{}-00000000000000aa", chrono::Utc::now().timestamp_millis());
        let old = format!("recordings/stores/minio/{folder}/1760000009000-00000000000000aa");
        std::fs::copy(root().join(old), store.path().join(folder).join(&name)).unwrap();
        self.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
        let url = format!("file://{}", store.path().display());
        self.fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &url);
        self.source(&format!(
            "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
             min_first_timestamp, max_last_timestamp, block_first_timestamps, \
             block_last_timestamps, block_urls) SELECT 'session-now', 1, 'alice', now(), now(), \
             [now()], [now()], ['s3://{folder}/{name}?range=bytes=0-297'];"
        ));
        store
    }

    /// Live events of the second project, as in `target.sql`.
    async fn live_events(&self) {
        let sql = std::fs::read_to_string(root().join("clickhouse/target.sql")).unwrap();
        let insert = sql.split("INSERT INTO target.events").nth(1).unwrap();
        let insert = insert.split(";\n").next().unwrap();
        let insert = insert.replace("(2, '", &format!("({TWO}, '"));
        self.sql(&format!(
            "INSERT INTO events {}",
            insert.trim_end_matches(';')
        ))
        .await;
    }
}

fn ids(list: &str) -> BTreeSet<String> {
    list.split(' ').map(str::to_owned).collect()
}

fn has(report: &Value, text: &str) -> bool {
    findings(report).iter().any(|found| found.contains(text))
}

#[tokio::test]
async fn events_are_copied_once_with_their_ids_and_deletes_are_respected() {
    let history = History::new("history_events").await;
    let (code, report) = history.report(&["copy", "--events"]).await;
    // Other environments of the source are not here: that is a warning, not a stop.
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let want =
        "e01 e02 e03 e04 e05 e06 e07 e08 e09 e10 e11 e12 e13 e14 e17 e18 e19 e22 e24 e27 e28";
    assert_eq!(history.copied(ONE).await, ids(want));
    for text in [
        "info events [environment 1] left out: their person was deleted (3)",
        "info events [environment 1] left out: deleted one by one (3)",
        "info events [environment 1] properties that are not valid JSON. They were copied as they are (1)",
        "warning events [environment 3] is being deleted at the source. Nothing of it is copied (1)",
        "warning events [environment 4] no longer exists at the source, but still has data",
    ] {
        assert!(has(&report, text), "{text}: {:#?}", findings(&report));
    }

    #[derive(Deserialize)]
    struct Row {
        event: String,
        distinct_id: String,
        properties: String,
        elements_chain: String,
        day: String,
        group_0: String,
        session_id: String,
        person_id: Uuid,
        person_mode: String,
        micros: i64,
    }
    let one = async |id: &str| {
        let sql = format!(
            "SELECT event, distinct_id, properties, elements_chain, \
             toString(toDate(timestamp)) AS day, group_0, session_id, person_id, \
             toString(person_mode) AS person_mode, toUnixTimestamp64Micro(timestamp) AS micros \
             FROM events FINAL WHERE team_id = {ONE} AND endsWith(toString(uuid), '{id}') \
             ORDER BY day, event"
        );
        history.rows::<Row>(&sql).await
    };
    let first = &one("e01").await[0];
    assert_eq!(first.micros, 1_772_359_200_123_456);
    assert!(
        first.properties.contains(r#""plan":"pro""#),
        "the newest version counts"
    );
    let same: Vec<_> = one("e03").await;
    let same: Vec<_> = same.iter().map(|row| (&*row.day, &*row.event)).collect();
    let want = [
        ("2026-03-01", "signup"),
        ("2026-03-01", "signup again"),
        ("2026-03-02", "signup"),
    ];
    assert_eq!(same, want);
    assert_eq!(one("e04").await[0].group_0, "acme");
    assert_eq!(one("e02").await[0].session_id, "session-a");
    let odd = &one("e06").await[0];
    assert_eq!((&*odd.event, &*odd.distinct_id), ("ünïcode 🦔", "usér 🦔"));
    for text in [
        r"a\u0000b",
        r"\ud83d",
        "9007199254740993",
        r#""twice":1,"twice":2"#,
    ] {
        assert!(odd.properties.contains(text), "{text}");
    }
    assert_eq!(one("e07").await[0].properties, r#"{"cut":"of"#);
    assert_eq!(one("e08").await[0].person_mode, "propertyless");
    assert!(
        one("e12").await[0]
            .elements_chain
            .ends_with(r#"nth-of-type="2""#)
    );
    assert_eq!(one("e18").await[0].day, "2129-11-05");
    assert!(!one("e17").await[0].person_id.is_nil());

    #[derive(Deserialize, PartialEq, Debug)]
    struct Person {
        distinct_id: String,
        person: String,
        gone: u8,
    }
    let sql = format!(
        "SELECT distinct_id, right(toString(person_id), 4) AS person, is_deleted AS gone \
         FROM person_overrides FINAL WHERE team_id = {ONE} ORDER BY distinct_id"
    );
    let overrides: Vec<Person> = history.rows(&sql).await;
    let anon = overrides
        .iter()
        .find(|row| row.distinct_id == "anon-1")
        .unwrap();
    assert_eq!((&*anon.person, anon.gone), ("3318", 0));
    let copy = overrides
        .iter()
        .find(|row| row.distinct_id == "copy")
        .unwrap();
    assert_eq!(copy.gone, 1);

    let marked: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM teams WHERE ingested_event ORDER BY id")
            .fetch_all(&history.fixture.target)
            .await
            .unwrap();
    assert_eq!(marked, [ONE, TWO]);

    // The end of the migration waits for the comparison.
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(open.contains("- events: 1 of "), "{open}");
    assert!(
        open.contains("- recordings: nothing is copied yet"),
        "{open}"
    );
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(!open.contains("- events: "), "{open}");
    let totals = &report["sections"][0]["tables"][0]["rows"][0];
    // 29 uuids of the first project, one of them with three keys.
    assert_eq!(
        (&totals[0], &totals[3], &totals[4], &totals[5]),
        (&json!(1), &json!(29), &json!(6), &json!(0))
    );
    history.end().await;
}

#[tokio::test]
async fn a_copy_goes_on_after_an_interruption_and_finds_what_came_later() {
    let history = History::new("history_later").await;
    let run = history
        .fixture
        .run_until(&["copy", "--events"], |line| line.contains("2025-12-24"))
        .await;
    assert_eq!(run.code, 5, "{}", run.said);
    let some = history.copied(ONE).await;
    assert!(some.contains("e24") && !some.contains("e01"), "{some:?}");
    let run = history.fixture.run(&["verify", "--events"]).await;
    assert_eq!(run.code, 1);
    assert!(
        run.said.contains("the copy is not finished"),
        "{}",
        run.said
    );
    let run = history.fixture.run(&["copy", "--events"]).await;
    assert_eq!(run.code, 3, "{}", run.said);
    assert!(run.said.contains("going on"), "{}", run.said);
    assert!(
        !run.said.contains("2025-12-22"),
        "a finished day was copied again: {}",
        run.said
    );

    // An event for an old day, a deleted event, and a merge.
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) VALUES \
         ('00000000-0000-7000-8000-000000000c01', 'late', '{}', '2026-03-01 07:00:00', 1, 'alice', \
         now(), '00000000-0000-4000-8000-000000000401', 'full', now(), now()); \
         INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, \
         version) VALUES (1, 'visitor-1', '00000000-0000-4000-8000-000000000402', 0, 3);",
    );
    history
        .fixture
        .sql(
            "INSERT INTO posthog_asyncdeletion VALUES \
             (50, 5, 1, '00000000-0000-7000-8000-000000000e05', now() - interval '61 minutes', \
             now() - interval '60 minutes')",
        )
        .await;
    // As if the first copy was two hours ago: the delete came and was done since.
    sqlx::query(
        "UPDATE migration_units SET cursor = jsonb_set(cursor, '{watermark}', \
         to_jsonb(to_char(now() AT TIME ZONE 'UTC' - interval '2 hours', \
         'YYYY-MM-DD HH24:MI:SS'))) WHERE entity = 'events' AND unit = 'pass'",
    )
    .execute(&history.fixture.target)
    .await
    .unwrap();
    history.source("ALTER TABLE sharded_events DELETE WHERE toString(uuid) LIKE '%000000000e05' SETTINGS mutations_sync = 0;");
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    assert!(has(
        &report,
        "events that have arrived at the source since the last copy"
    ));

    let run = history.fixture.run(&["copy", "--events"]).await;
    assert_eq!(run.code, 3, "{}", run.said);
    let copied = history.copied(ONE).await;
    assert!(copied.contains("c01"), "{copied:?}");
    assert!(!copied.contains("e05"), "{copied:?}");
    #[derive(Deserialize)]
    struct Count {
        count: u64,
    }
    let sql = "SELECT count() AS count FROM person_overrides FINAL WHERE distinct_id = 'visitor-1'";
    assert_eq!(history.rows::<Count>(sql).await[0].count, 1);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));

    // A lost event is found, and says where.
    history
        .sql(&format!(
            "DELETE FROM events WHERE team_id = {ONE} AND endsWith(toString(uuid), 'e09')"
        ))
        .await;
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4);
    assert!(has(&report, "events of the source that are not here (1)"));
    let row = &report["sections"][0]["tables"][1]["rows"][0];
    assert_eq!(
        (&row[0], &row[1], &row[2], &row[6]),
        (
            &json!(1),
            &json!("2026-03-02"),
            &json!("$pageview"),
            &json!(1)
        )
    );
    history.end().await;
}

#[tokio::test]
async fn live_events_stay_and_forwarded_ones_are_not_copied() {
    let mut history = History::new("history_mirror").await;
    history
        .fixture
        .set("MIRROR_URL", "https://old.example.test");
    history.fixture.set("MIRROR_MARKER", "fixture-1");
    history.live_events().await;
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    assert_eq!(history.copied(TWO).await, ids("e15 f06 f07 f08 f09 f10"));
    assert!(has(
        &report,
        "[environment 2] left out: we have sent them there (4)"
    ));
    assert!(has(
        &report,
        "[environment 2] we have sent them there, but they are not here"
    ));

    #[derive(Deserialize)]
    struct Row {
        properties: String,
    }
    let sql = "SELECT properties FROM events FINAL WHERE endsWith(toString(uuid), 'f01')";
    let rows: Vec<Row> = history.rows(sql).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].properties, r#"{"live":true}"#);

    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4);
    assert!(
        has(&report, "but they are not here"),
        "{:#?}",
        findings(&report)
    );
    // Sent to both sides around midnight.
    assert!(
        has(&report, "events that are here twice"),
        "{:#?}",
        findings(&report)
    );
    // Ours was only late.
    history
        .sql(&format!(
            "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, version) VALUES \
             ({TWO}, '00000000-0000-7000-8000-000000000f05', '$pageview', 'bob', \
             '2026-04-02 09:04:00', 5)"
        ))
        .await;
    let (code, later) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&later));
    assert!(!has(&later, "but they are not here"));

    // Its person was deleted here, and the event arrived there after that. A new event of the
    // day lets the copy look at it again.
    history
        .sql("DELETE FROM events WHERE endsWith(toString(uuid), 'f05')")
        .await;
    sqlx::query(
        "INSERT INTO person_deletions (team_id, person_uuid, distinct_ids, delete_events, \
         requested_at) VALUES ($1, gen_random_uuid(), '{bob}', true, '2026-04-02 09:04:00.5+00')",
    )
    .bind(TWO)
    .execute(&history.fixture.target)
    .await
    .unwrap();
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) VALUES \
         ('00000000-0000-7000-8000-000000000b77', 'new', '{}', '2026-04-02 09:30:00', 2, 'carol', \
         now(), '00000000-0000-4000-8000-000000000421', 'full', now(), now());",
    );
    let (code, later) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&later));
    assert!(!has(&later, "but they are not here"));
    assert!(
        has(&later, "[environment 2] left out: their person was deleted"),
        "{:#?}",
        findings(&later)
    );
    history.end().await;
}

#[tokio::test]
async fn an_environment_that_is_not_here_stops_the_migration() {
    let history = History::new("history_missing").await;
    sqlx::query("DELETE FROM teams WHERE id = $1")
        .bind(ONE)
        .execute(&history.fixture.target)
        .await
        .unwrap();
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 4);
    assert!(has(&report, "blocker events [environment 1] is not here"));
    assert!(history.copied(ONE).await.is_empty());
    assert!(history.copied(TWO).await.contains("e15"));
    history.end().await;
}

/// Events can have parts that posthog-js has packed: one character per byte. They are
/// copied as they are, and the samples show them unpacked.
fn unpack(event: &mut Value) {
    if event.as_object_mut().unwrap().remove("cv").is_none() {
        return;
    }
    let open = |value: &mut Value| {
        let Some(text) = value.as_str() else { return };
        let bytes: Vec<u8> = text
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap())
            .collect();
        *value = if bytes.starts_with(&[0x1f, 0x8b]) {
            serde_json::from_reader(flate2::read::GzDecoder::new(&*bytes)).unwrap()
        } else {
            serde_json::from_slice(&zstd::decode_all(&*bytes).unwrap()).unwrap()
        };
    };
    let data = &mut event["data"];
    open(data);
    for part in ["adds", "removes", "texts", "attributes"] {
        if let Some(part) = data.get_mut(part) {
            open(part);
        }
    }
}

/// By session and window: the events.
type Recordings = BTreeMap<String, BTreeMap<String, Vec<Value>>>;

impl History {
    async fn recordings(&self) -> Recordings {
        #[derive(Deserialize)]
        struct Row {
            session_id: String,
            location: String,
            offset: usize,
            length: usize,
        }
        let sql = format!(
            "SELECT session_id, location, offset, length FROM replay_blocks FINAL \
             WHERE team_id = {ONE} AND is_deleted = 0 ORDER BY session_id, first_timestamp"
        );
        let mut found = Recordings::new();
        for row in self.rows::<Row>(&sql).await {
            let file = self.files.path().join("blobs").join(&row.location);
            let data = std::fs::read(file).unwrap();
            let data = &data[row.offset..row.offset + row.length];
            let text = zstd::decode_all(data).unwrap();
            let session = found.entry(row.session_id).or_default();
            for line in text
                .split(|byte| *byte == b'\n')
                .filter(|line| !line.is_empty())
            {
                let (window, mut event): (String, Value) = serde_json::from_slice(line).unwrap();
                unpack(&mut event);
                session.entry(window).or_default().push(event);
            }
        }
        found
    }
}

/// Those that the stores and the index of the fixtures have.
fn expected() -> Recordings {
    let mut sessions = samples();
    // A file and rows in older formats. The rows are only reported.
    sessions.retain(|id, _| id != "lts" && id != "session-ch");
    sessions
}

fn samples() -> Recordings {
    let text = std::fs::read_to_string(root().join("recordings/expected.json")).unwrap();
    let mut file: Value = serde_json::from_str(&text).unwrap();
    let sessions: BTreeMap<String, Option<BTreeMap<String, Vec<Value>>>> =
        serde_json::from_value(file["sessions"].take()).unwrap();
    let sessions = sessions.into_iter();
    sessions
        .filter_map(|(id, windows)| Some((id, windows?)))
        .collect()
}

/// The recordings of the fixtures are older than their retention.
const KEEP: &str = "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
     min_first_timestamp, max_last_timestamp, retention_period_days) \
     SELECT session_id, team_id, 'alice', max(min_first_timestamp), max(max_last_timestamp), 3650 \
     FROM sharded_session_replay_events WHERE distinct_id != '' GROUP BY session_id, team_id;";

#[tokio::test]
async fn recordings_are_copied_from_all_stores() {
    let mut history = History::new("history_recordings").await;
    // A pinned recording that is only in its own file.
    let store = tempfile::tempdir().unwrap();
    let file = "posthog/session_recordings_lts/team_id/1/session_id/session-lts";
    let file = store.path().join(file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::copy(
        root().join("recordings/legacy/lts-2022-12-22.json.gz"),
        &file,
    )
    .unwrap();
    history.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
    let url = format!("file://{}", store.path().display());
    history.fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &url);

    let (_, report) = history.report(&["copy", "--recordings"]).await;
    assert!(
        has(&report, "left out: older than their retention"),
        "{:#?}",
        findings(&report)
    );
    assert_eq!(
        history.recordings().await.keys().collect::<Vec<_>>(),
        ["session-lts"]
    );

    history.source(KEEP);
    let (code, report) = history.report(&["copy", "--recordings"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let mut found = history.recordings().await;
    let pinned = found.remove("session-lts");
    assert!(pinned.is_some());
    assert_eq!(pinned, samples().remove("lts"));
    let want = expected();
    assert_eq!(
        found.keys().collect::<Vec<_>>(),
        want.keys().collect::<Vec<_>>()
    );
    assert_eq!(found, want);
    assert!(
        has(&report, "have blocks that are in none of the stores"),
        "{:#?}",
        findings(&report)
    );
    assert!(
        has(&report, "left out: deleted at the source (1)"),
        "{:#?}",
        findings(&report)
    );

    // Nothing is stored twice, and a delete at the source counts here.
    let run = history.fixture.run(&["copy", "--recordings"]).await;
    assert_eq!(run.code, 3, "{}", run.said);
    history.source(
        "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
         min_first_timestamp, max_last_timestamp, is_deleted) \
         VALUES ('session-b', 1, '', now(), now(), 1);",
    );
    let run = history.fixture.run(&["copy", "--recordings"]).await;
    assert_eq!(run.code, 3, "{}", run.said);
    // It is noted here, and a job of the server removes it.
    let noted: Vec<(i64, String)> =
        sqlx::query_as("SELECT team_id, session_id FROM recording_deletions")
            .fetch_all(&history.fixture.target)
            .await
            .unwrap();
    assert_eq!(noted, [(ONE, "session-b".to_owned())]);
    let jobs: Vec<String> =
        sqlx::query_scalar("SELECT payload::text FROM jobs WHERE kind = 'replay.delete'")
            .fetch_all(&history.fixture.target)
            .await
            .unwrap();
    assert!(jobs.iter().any(|job| job.contains("session-b")), "{jobs:?}");
    let mut found = history.recordings().await;
    let mut want = expected();
    for id in ["session-lts", "session-b"] {
        found.remove(id);
        want.remove(id);
    }
    assert_eq!(found, want);
    history.end().await;
}

#[tokio::test]
async fn only_the_part_before_our_own_recording_is_copied() {
    let history = History::new("history_overlap").await;
    history.source(KEEP);
    history
        .sql(&format!(
            "INSERT INTO replay_blocks (team_id, session_id, block_id, window_id, distinct_id, \
             first_timestamp, last_timestamp, location, version, expires_at) VALUES ({ONE}, \
             'session-a', generateUUIDv4(), 'win-1', 'alice', \
             fromUnixTimestamp64Milli(1760000060000), fromUnixTimestamp64Milli(1760000120000), \
             'none', 5, now() + 1000000)"
        ))
        .await;
    let (_, report) = history.report(&["copy", "--recordings"]).await;
    assert!(
        has(&report, "were also recorded here"),
        "{:#?}",
        findings(&report)
    );
    #[derive(Deserialize, PartialEq, Debug)]
    struct Row {
        window_id: String,
        events: u64,
    }
    let sql = "SELECT window_id, sum(event_count) AS events FROM replay_blocks FINAL \
               WHERE session_id = 'session-a' AND version = 0 GROUP BY window_id ORDER BY window_id";
    let rows: Vec<Row> = history.rows(sql).await;
    let rows: Vec<_> = rows
        .iter()
        .map(|row| (&*row.window_id, row.events))
        .collect();
    // Three of five events of the first window came before ours.
    assert_eq!(rows, [("win-1", 3), ("win-2", 2)]);
    history.end().await;
}

#[tokio::test]
async fn a_recording_that_may_still_arrive_here_is_not_copied_yet() {
    let mut history = History::new("history_recent").await;
    history
        .fixture
        .set("MIRROR_URL", "https://old.example.test");
    history.fixture.set("MIRROR_MARKER", "fixture-1");
    let store = history.recording_of_now();
    let (_, report) = history.report(&["copy", "--recordings"]).await;
    assert!(has(&report, "are too recent"), "{:#?}", findings(&report));
    assert!(history.recordings().await.is_empty());

    // Our part has arrived: the second of its two events was also recorded here.
    history
        .sql(&format!(
            "INSERT INTO replay_blocks (team_id, session_id, block_id, window_id, distinct_id, \
             first_timestamp, last_timestamp, location, version, expires_at) VALUES ({ONE}, \
             'session-now', generateUUIDv4(), 'win-9', 'alice', \
             fromUnixTimestamp64Milli(1760000000006), fromUnixTimestamp64Milli(1760000000006), \
             'none', 5, now() + 1000000)"
        ))
        .await;
    // The copy has left the rest for later, so it is not missing.
    let (_, report) = history.report(&["verify", "--recordings"]).await;
    assert!(has(&report, "are too recent"), "{:#?}", findings(&report));
    assert!(!has(&report, "not here."), "{:#?}", findings(&report));
    let (_, report) = history.report(&["copy", "--recordings"]).await;
    assert!(!has(&report, "are too recent"), "{:#?}", findings(&report));
    #[derive(Deserialize)]
    struct Row {
        events: u64,
    }
    let sql = "SELECT sum(event_count) AS events FROM replay_blocks FINAL \
               WHERE session_id = 'session-now' AND version = 0";
    assert_eq!(history.rows::<Row>(sql).await[0].events, 1);
    drop(store);
    history.end().await;
}

#[tokio::test]
async fn ai_events_get_their_prompts_answers_and_files_back() {
    let mut history = History::new("history_ai").await;
    let hash = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";
    let store = tempfile::tempdir().unwrap();
    let file = store.path().join(format!("ai-blobs/aio/1/sha256/{hash}"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "foo").unwrap();
    history.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
    let url = format!("file://{}", store.path().display());
    history.fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &url);

    let event = |id: &str, properties: &str| {
        format!(
            "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
             created_at, person_id, person_mode, _timestamp, inserted_at) VALUES \
             ('00000000-0000-7000-8000-000000000{id}', '$ai_generation', '{properties}', \
             '2026-03-02 19:30:00', 1, 'alice', now(), '00000000-0000-4000-8000-000000000401', \
             'full', now(), now());"
        )
    };
    let texts = |id: &str, trace: &str, input: &str, at: &str| {
        format!(
            "INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, \
             properties, trace_id, input, _timestamp) VALUES \
             ('00000000-0000-7000-8000-000000000{id}', '$ai_generation', '2026-03-02 19:30:00', 1, \
             'alice', '{{}}', '{trace}', '{input}', '{at}');"
        )
    };
    let bare = format!(
        r#"[{{"type":"base64","media_type":"image/png","data":"phaiblob://v1/sha256/{hash}?mime=image%2Fpng&size=3"}}]"#
    );
    let lost = format!(
        r#"["phaiblob://v1/sha256/{}?mime=image%2Fpng&size=3"]"#,
        "0".repeat(64)
    );
    history.source(
        &[
            // The source has no trace for an id that is a number.
            event("a01", r#"{"$ai_trace_id":7}"#),
            texts("a01", "", r#""old""#, "2026-03-02 19:30:01"),
            texts("a01", "", &bare, "2026-03-02 19:30:02"),
            // Expired.
            event("a02", r#"{"$ai_trace_id":"gone"}"#),
            // From before the source had the table.
            event("a03", r#"{"$ai_input":"inline","$ai_trace_id":"x"}"#),
            // Its event was deleted.
            texts("a04", "t", r#""secret""#, "2026-03-02 19:30:01"),
            event("a05", r#"{"$ai_trace_id":"t"}"#),
            texts("a05", "t", &lost, "2026-03-02 19:30:01"),
        ]
        .concat(),
    );
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    for text in [
        "AI events whose texts have expired at the source",
        "files that are in none of the stores",
    ] {
        let found = findings(&report);
        let one = found.iter().find(|found| found.contains(text));
        assert!(one.is_some_and(|one| one.contains("(1)")), "{found:#?}");
    }
    #[derive(Deserialize)]
    struct Row {
        id: String,
        properties: String,
    }
    let all = async || {
        let sql = format!(
            "SELECT right(toString(uuid), 3) AS id, properties FROM events FINAL \
             WHERE team_id = {ONE} AND event = '$ai_generation'"
        );
        let rows = history.rows::<Row>(&sql).await.into_iter();
        rows.map(|row| (row.id, row.properties))
            .collect::<BTreeMap<_, _>>()
    };
    let first = all().await;
    let ids: Vec<&str> = first.keys().map(String::as_str).collect();
    assert_eq!(ids, ["a01", "a02", "a03", "a05", "e13"]);
    assert_eq!(
        first["e13"],
        r#"{"$ai_trace_id":"trace-1","$ai_model":"example-model","$ai_input_tokens":12,"$ai_input":[{"role":"user","content":"Hëllo"},{"role":"user","content":"data:image/png;base64,Zm9v"}],"$ai_output_choices":"plain text"}"#
    );
    assert_eq!(
        first["a01"],
        r#"{"$ai_trace_id":7,"$ai_input":[{"type":"base64","media_type":"image/png","data":"Zm9v"}]}"#
    );
    assert_eq!(first["a02"], r#"{"$ai_trace_id":"gone"}"#);
    assert_eq!(first["a03"], r#"{"$ai_input":"inline","$ai_trace_id":"x"}"#);
    assert!(first["a05"].contains("phaiblob://"));

    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    assert!(has(&report, "the source has only the texts, and no event"));
    let tables = report["sections"][0]["tables"].as_array().unwrap();
    let table = tables
        .iter()
        .find(|table| table["title"] == "Prompts and answers of AI events")
        .unwrap();
    assert_eq!(table["rows"], json!([[1, 3, 0, 1]]));

    // The source forgets them, and the day is copied once more.
    history.source(
        "SYSTEM START MERGES sharded_ai_events; ALTER TABLE sharded_ai_events DELETE WHERE toString(uuid) NOT LIKE '%a05' \
         SETTINGS mutations_sync = 2;",
    );
    history.source(&event("a06", "{}"));
    let run = history.fixture.run(&["copy", "--events"]).await;
    assert!(run.said.contains("2026-03-02"), "{}", run.said);
    let second = all().await;
    assert_eq!(second["a06"], "{}");
    for id in ids {
        assert_eq!(second[id], first[id], "{id}");
    }

    // A text that is not here as it is there.
    history.source(&texts("a05", "t", r#""other""#, "2026-03-02 19:30:09"));
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    assert!(has(
        &report,
        "whose prompts, answers or files are not here as they are at the source (1)"
    ));
    history.end().await;
}

/// The most memory that this process has had, in MB. The command runs in it.
fn peak_memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let peak = peak.unwrap().trim().trim_end_matches(" kB");
    peak.parse::<u64>().unwrap() / 1024
}

const MB: usize = 1 << 20;

/// Events with pictures of 1 MB: text that hardly gets smaller.
fn pictures() -> impl FnMut(usize) -> String {
    let mut random = 1_u64;
    let mut noise = move || {
        let mut text = String::with_capacity(MB + 16);
        while text.len() < MB {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            text.push_str(&format!("{random:016x}"));
        }
        text
    };
    move |time| {
        let time = 1_760_000_000_000 + time;
        format!(
            "{{\"type\":3,\"timestamp\":{time},\"data\":{{\"picture\":\"{}\"}}}}",
            noise()
        )
    }
}

/// A session in the index of the source.
fn indexed(id: &str, blocks: &[String]) -> String {
    let times = vec!["now()"; blocks.len()].join(",");
    format!(
        "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
         min_first_timestamp, max_last_timestamp, block_first_timestamps, \
         block_last_timestamps, block_urls, retention_period_days) SELECT '{id}', 1, 'alice', \
         now(), now(), [{times}], [{times}], [{}], 3650;",
        blocks.join(",")
    )
}

#[derive(Deserialize, Debug, PartialEq)]
struct Large {
    id: String,
    events: u64,
    blocks: u64,
}

impl History {
    async fn large(&self) -> Vec<Large> {
        let sql = "SELECT session_id AS id, sum(event_count) AS events, count() AS blocks \
                   FROM replay_blocks FINAL WHERE startsWith(session_id, 'large') GROUP BY id \
                   ORDER BY id";
        self.rows(sql).await
    }

    /// Copies and compares, and says how much memory that needed.
    async fn copy_large(&self, texts: &[&str], want: &[(&str, u64, u64)]) {
        // Making them needed memory too.
        println!("PEAK before {} MB", peak_memory());
        std::fs::write("/proc/self/clear_refs", "5").unwrap();
        println!("PEAK at the start {} MB", peak_memory());
        let (code, report) = self.report(&["copy", "--recordings"]).await;
        assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
        for text in texts {
            assert!(has(&report, text), "{text}: {:#?}", findings(&report));
        }
        let want = want.iter().map(|&(id, events, blocks)| Large {
            id: id.into(),
            events,
            blocks,
        });
        assert_eq!(self.large().await, want.collect::<Vec<_>>());
        let (code, report) = self.report(&["verify", "--recordings"]).await;
        assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
        let peak = peak_memory();
        println!("PEAK {peak} MB");
        assert!(peak < 512, "{peak} MB");
    }

    /// One more store at the source, and what it has.
    fn third_store(&mut self) -> tempfile::TempDir {
        let store = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(store.path().join("posthog")).unwrap();
        self.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "third");
        let url = format!("file://{}", store.path().display());
        self.fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &url);
        store
    }
}

/// Recordings of up to 512 MB are copied whole by a program that has 512 MB itself.
#[tokio::test]
async fn large_recordings_need_little_memory() {
    let mut history = History::new("history_large").await;
    let store = history.third_store();
    let folder = "session_recordings/30d";
    let objects = store.path().join("posthog").join(folder);
    std::fs::create_dir_all(&objects).unwrap();
    let mut event = pictures();
    let object = |number: usize, text: &[u8]| {
        let name = format!("{}-00000000000000aa", 1_760_000_100_000 + number);
        let data = snap::raw::Encoder::new().compress_vec(text).unwrap();
        std::fs::write(objects.join(&name), &data).unwrap();
        format!(
            "'s3://posthog/{folder}/{name}?range=bytes=0-{}'",
            data.len() - 1
        )
    };
    let mut blocks = Vec::new();
    for block in 0..5 {
        let lines = (0..30).map(|n| {
            let window = if n % 3 == 0 { "one" } else { "two" };
            format!("[\"{window}\",{}]\n", event(block * 100 + n))
        });
        let lines: String = lines.collect();
        blocks.push(object(block, lines.as_bytes()));
    }
    // Gone before the measurement, which is of the whole process.
    let too_large = {
        let mut text = b"[\"one\",{\"timestamp\":1760000000000}".to_vec();
        text.resize(text.len() + 161 * MB, b' ');
        text.extend(b"]\n");
        object(90, &text)
    };
    let with_one = [&blocks[..1], &[too_large], &blocks[1..2]].concat();
    // 600 MB. Each block has its place once here.
    let endless = [&blocks[..], &blocks, &blocks, &blocks].concat();
    history.source(&indexed("large-block", &with_one));
    history.source(&indexed("large-endless", &endless));
    let texts = [
        "are longer than 512 MB. Only their first part was copied (1)",
        "have a block of more than 160 MB, or a file of more than 256 MB",
    ];
    let want = [("large-block", 60, 4), ("large-endless", 150, 10)];
    history.copy_large(&texts, &want).await;
    history.end().await;
}

/// The same for the format v1: in many files that overlap, and in one that is nearly as large
/// as a file can be.
#[tokio::test]
async fn large_files_of_older_formats_need_little_memory() {
    let mut history = History::new("history_large_files").await;
    let store = history.third_store();
    let create = |id: &str, name: &str| {
        let folder = format!("posthog/session_recordings/team_id/1/session_id/{id}");
        let folder = store.path().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::fs::File::create(folder.join(name)).unwrap();
        flate2::write::GzEncoder::new(file, flate2::Compression::fast())
    };
    history.source(&indexed("large-old", &[]));
    history.source(&indexed("large-one", &[]));
    let mut event = pictures();
    let mut last = String::new();
    for file in 0..5 {
        let mut file = create(
            "large-old",
            &format!("{}-{file}", 1_760_000_000_000_u64 + file),
        );
        for n in 0..20 {
            let next = event(n);
            let text = [&*next, &*last].into_iter().filter(|text| !text.is_empty());
            let text = text.collect::<Vec<_>>().join(",");
            writeln!(file, "{{\"window_id\":\"w\",\"data\":[{text}]}}").unwrap();
            last = next;
        }
        file.finish().unwrap();
    }
    let mut file = create("large-one", "1760000000000-0");
    let picture = "x".repeat(MB);
    write!(file, "{{\"window_id\":\"w\",\"data\":[").unwrap();
    for n in 0..250 {
        let comma = if n == 0 { "" } else { "," };
        let time = 1_760_000_000_000_u64 + n;
        write!(
            file,
            "{comma}{{\"type\":3,\"timestamp\":{time},\"data\":\"{picture}\"}}"
        )
        .unwrap();
    }
    writeln!(file, "]}}").unwrap();
    file.finish().unwrap();
    drop((last, picture));

    // A part ends with the event that makes it longer than 32 MB.
    let want = [("large-old", 100, 4), ("large-one", 250, 8)];
    history.copy_large(&[], &want).await;
    history.end().await;
}

/// Once old files expire at the source, the copy here is the only one that is whole.
#[tokio::test]
async fn an_old_recording_that_loses_a_file_at_the_source_stays_whole_here() {
    let mut history = History::new("history_shorter").await;
    let store = history.third_store();
    let folder = "posthog/session_recordings/team_id/1/session_id/large-lost";
    let folder = store.path().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    let mut event = pictures();
    for file in 0..3 {
        let to = std::fs::File::create(folder.join(format!("176000000000{file}-{file}"))).unwrap();
        let mut to = flate2::write::GzEncoder::new(to, flate2::Compression::fast());
        for n in 0..16 {
            let event = event(file * 100 + n);
            writeln!(to, "{{\"window_id\":\"w\",\"data\":[{event}]}}").unwrap();
        }
        to.finish().unwrap();
    }
    history.source(&indexed("large-lost", &[]));
    let events = async |name: &str| {
        let recordings = history.recordings().await;
        let events = &recordings["large-lost"]["w"];
        let times = events
            .iter()
            .map(|event| event["timestamp"].as_u64().unwrap() % 1000);
        let mut times: Vec<u64> = times.collect();
        times.sort_unstable();
        let all: Vec<u64> = (0..3)
            .flat_map(|file| file * 100..file * 100 + 16)
            .collect();
        assert_eq!(times, all, "{name}");
    };
    history.report(&["copy", "--recordings"]).await;
    events("after the copy").await;

    // A part that cannot be read here has no events that the source could lack.
    let sql = "SELECT location FROM replay_blocks FINAL WHERE session_id = 'large-lost' \
               ORDER BY first_timestamp LIMIT 1";
    #[derive(Deserialize)]
    struct Block {
        location: String,
    }
    let block = &history.rows::<Block>(sql).await[0];
    std::fs::write(
        history.files.path().join("blobs").join(&block.location),
        "x".repeat(40 * MB),
    )
    .unwrap();
    let (code, report) = history.report(&["verify", "--recordings"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    history.report(&["copy", "--recordings"]).await;
    events("after a repair").await;

    std::fs::remove_file(folder.join("1760000000000-0")).unwrap();
    for name in ["the first time", "again"] {
        let (code, report) = history.report(&["verify", "--recordings"]).await;
        assert!([0, 3].contains(&code), "{name}: {:#?}", findings(&report));
        assert!(
            has(&report, "parts here that the source does not have"),
            "{name}"
        );
        // As if something else of the day had been found.
        sqlx::query(
            "UPDATE migration_units SET cursor = cursor || '{\"is_open\": true, \"repair\": true}' \
                     WHERE entity LIKE 'recording%' AND jsonb_typeof(cursor) = 'object'",
        )
        .execute(&history.fixture.target)
        .await
        .unwrap();
        history.report(&["copy", "--recordings"]).await;
        events(name).await;
    }
    history.end().await;
}

/// An S3 server with the files of a directory, which refuses to give some of them.
struct Failing {
    endpoint: String,
    refused: Arc<Mutex<Vec<String>>>,
}

impl Failing {
    async fn new(root: PathBuf) -> Self {
        use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
        let refused = Arc::new(Mutex::new(Vec::<String>::new()));
        let refuses = refused.clone();
        let answer = move |method: Method, uri: Uri, headers: HeaderMap| {
            let (root, refuses) = (root.clone(), refuses.clone());
            async move {
                let path = uri.path().trim_matches('/').to_owned();
                let dated = [
                    (
                        header::LAST_MODIFIED,
                        "Wed, 01 Jan 2025 00:00:00 GMT".to_owned(),
                    ),
                    (header::ETAG, "\"1\"".to_owned()),
                ];
                if let Some(query) = uri.query().filter(|query| query.contains("list-type")) {
                    let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
                    let prefix = pairs.find(|(name, _)| *name == "prefix");
                    let prefix = prefix.map_or("", |(_, prefix)| prefix).replace("%2F", "/");
                    let folder = root.join(&path).join(&prefix);
                    let files = std::fs::read_dir(folder).into_iter().flatten();
                    let files = files.map(|file| {
                        let file = file.unwrap();
                        format!(
                            "<Contents><Key>{}/{}</Key><LastModified>2025-01-01T00:00:00.000Z\
                             </LastModified><ETag>1</ETag><Size>{}</Size></Contents>",
                            prefix.trim_matches('/'),
                            file.file_name().display(),
                            file.metadata().unwrap().len()
                        )
                    });
                    let files: String = files.collect();
                    let text = format!(
                        "<ListBucketResult><IsTruncated>false</IsTruncated>{files}</ListBucketResult>"
                    );
                    return (StatusCode::OK, dated, HeaderMap::new(), text.into_bytes());
                }
                let mut more = HeaderMap::new();
                let Ok(data) = std::fs::read(root.join(&path)) else {
                    return (StatusCode::NOT_FOUND, dated, more, vec![]);
                };
                if method == Method::HEAD {
                    more.insert(header::CONTENT_LENGTH, data.len().into());
                    return (StatusCode::OK, dated, more, vec![]);
                }
                if refuses
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|name| path.ends_with(name))
                {
                    return (StatusCode::FORBIDDEN, dated, more, vec![]);
                }
                let range = headers[header::RANGE].to_str().unwrap();
                let (start, end) = range[6..].split_once('-').unwrap();
                let start: usize = start.parse().unwrap();
                let end = data.len().min(end.parse::<usize>().unwrap() + 1);
                let range = format!("bytes {start}-{}/{}", end - 1, data.len());
                more.insert(header::CONTENT_RANGE, range.parse().unwrap());
                (
                    StatusCode::PARTIAL_CONTENT,
                    dated,
                    more,
                    data[start..end].to_vec(),
                )
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let app = axum::Router::new().fallback(answer);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self { endpoint, refused }
    }

    fn refuse(&self, names: &[&str]) {
        *self.refused.lock().unwrap() = names.iter().map(|&name| name.to_owned()).collect();
    }
}

const NOT_READ: &str = "could not be read, since a store did not answer";

impl History {
    /// How many events and blocks are here of a session.
    async fn size(&self, session: &str) -> (u64, u64) {
        let sql = format!(
            "SELECT '' AS id, sum(event_count) AS events, count() AS blocks FROM replay_blocks FINAL \
             WHERE session_id = '{session}'"
        );
        let found = &self.rows::<Large>(&sql).await[0];
        (found.events, found.blocks)
    }

    async fn copy_with(&self, name: &str, is_read: bool) {
        let (code, report) = self.report(&["copy", "--recordings"]).await;
        assert_eq!(
            !has(&report, NOT_READ),
            is_read,
            "{name}: {:#?}",
            findings(&report)
        );
        assert_eq!(code == 4, !is_read, "{name}: {code}");
    }

    async fn third_server(&mut self, root: PathBuf) -> Failing {
        let store = Failing::new(root).await;
        for (name, value) in [
            ("NAME", "third"),
            ("ENDPOINT", &*store.endpoint),
            ("ACCESS_KEY", "test"),
            ("SECRET_KEY", "test"),
        ] {
            let name = format!("MIGRATE_SOURCE_STORE_3_{name}");
            self.fixture.set(&name, value);
        }
        store
    }
}

fn small(window: &str, time: u64) -> String {
    let time = 1_760_000_000_000 + time;
    format!("[\"{window}\",{{\"type\":3,\"timestamp\":{time},\"data\":{{}}}}]\n")
}

/// A recording in the format v1 of which a store does not give one file is not stored short.
#[tokio::test]
async fn old_files_that_a_store_does_not_give_are_read_again() {
    let mut history = History::new("history_not_given").await;
    let root = tempfile::tempdir().unwrap();
    let folder = "posthog/session_recordings/team_id/1/session_id/old-files";
    let folder = root.path().join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    for file in 0..3 {
        let to = std::fs::File::create(folder.join(format!("176000000000{file}-{file}"))).unwrap();
        let mut to = flate2::write::GzEncoder::new(to, flate2::Compression::fast());
        let time = 1_760_000_000_000_u64 + file;
        let event = format!("{{\"type\":3,\"timestamp\":{time},\"data\":{{}}}}");
        writeln!(to, "{{\"window_id\":\"w\",\"data\":[{event}]}}").unwrap();
        to.finish().unwrap();
    }
    history.source(&indexed("old-files", &[]));
    let store = history.third_server(root.path().to_owned()).await;

    store.refuse(&["1760000000001-1"]);
    history.copy_with("one file is refused", false).await;
    assert_eq!(history.size("old-files").await, (0, 0));
    store.refuse(&[]);
    history.copy_with("all are given", true).await;
    assert_eq!(history.size("old-files").await, (3, 1));
    let (code, report) = history.report(&["verify", "--recordings"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));

    // Nothing that is here gets worse either.
    history.source(&indexed("old-files", &[]));
    store.refuse(&["1760000000000-0"]);
    history.copy_with("the first file is refused", false).await;
    assert_eq!(history.size("old-files").await, (3, 1));
    store.refuse(&[]);
    history.copy_with("all are given again", true).await;
    assert_eq!(history.size("old-files").await, (3, 1));
    history.end().await;
}

/// A pinned recording is at the source twice: in blocks, and in a copy of its own.
#[tokio::test]
async fn a_pinned_recording_is_not_here_twice_after_a_store_failed() {
    let mut history = History::new("history_pinned").await;
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("posthog/session_recordings/30d");
    let copies = root.path().join("posthog/session_recordings_lts");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&copies).unwrap();
    let write = |path: PathBuf, text: String| {
        let data = snap::raw::Encoder::new()
            .compress_vec(text.as_bytes())
            .unwrap();
        std::fs::write(&path, &data).unwrap();
        let key = path.strip_prefix(root.path()).unwrap().display();
        format!("s3://{key}?range=bytes=0-{}", data.len() - 1)
    };
    let mut urls = Vec::new();
    for session in ["pin-a", "pin-b", "pin-c"] {
        let name = |n: u64| format!("176000010000{n}-0000000000000{session}");
        let one = write(
            folder.join(name(1)),
            [small("w", 0), small("w", 10)].concat(),
        );
        let two = write(
            folder.join(name(2)),
            [small("w", 20), small("w", 30)].concat(),
        );
        let text: String = (0..4).map(|n| small("w", n * 10)).collect();
        let copy = write(copies.join(name(3)), text);
        history
            .fixture
            .sql(&format!(
                "INSERT INTO posthog_sessionrecording (id, session_id, team_id, deleted, \
                 full_recording_v2_path) VALUES (gen_random_uuid(), '{session}', 1, false, '{copy}')"
            ))
            .await;
        urls.push([format!("'{one}'"), format!("'{two}'")]);
    }
    let new = |history: &History| {
        history.source(&indexed("pin-a", &urls[0]));
        history.source(&indexed("pin-b", &urls[1][..1]));
        history.source(&indexed("pin-c", &urls[2]));
    };
    new(&history);
    // Of this one a block is gone, so the copy of its own counts.
    std::fs::remove_file(folder.join("1760000100001-0000000000000pin-c")).unwrap();
    let store = history.third_server(root.path().to_owned()).await;

    store.refuse(&["1760000100001-0000000000000pin-a"]);
    history.copy_with("a block is refused", false).await;
    assert_eq!(history.size("pin-a").await, (0, 0));
    store.refuse(&[]);
    history.copy_with("all are given", true).await;
    assert_eq!(history.size("pin-a").await, (4, 2));
    // Each later copy takes the same form, whatever is refused.
    for name in ["1760000100001-", "1760000100002-", "1760000100003-"] {
        new(&history);
        let name = format!("{name}0000000000000pin-a");
        store.refuse(&[&name]);
        history.report(&["copy", "--recordings"]).await;
        assert_eq!(history.size("pin-a").await, (4, 2), "{name}");
    }
    store.refuse(&[]);
    // Blocks that are gone for good: the copy of its own does not come in addition.
    std::fs::remove_file(folder.join("1760000100001-0000000000000pin-a")).unwrap();
    new(&history);
    history.copy_with("a block has expired", true).await;
    assert_eq!(history.size("pin-a").await, (4, 2));

    // Nobody has pinned it any more: the block that is left does not come in addition.
    assert_eq!(history.size("pin-c").await, (4, 1));
    let sql = "UPDATE posthog_sessionrecording SET full_recording_v2_path = NULL \
               WHERE session_id = 'pin-c'";
    history.fixture.sql(sql).await;
    new(&history);
    let (_, report) = history.report(&["copy", "--recordings"]).await;
    let text = "parts here that the source does not have";
    assert!(has(&report, text), "{:#?}", findings(&report));
    assert_eq!(history.size("pin-c").await, (4, 1));
    history.end().await;
}

#[derive(Deserialize, Debug)]
#[allow(dead_code)]
struct Needed {
    mb: u64,
    sql: String,
}

impl History {
    /// The questions of the program that needed most at the target.
    async fn most_memory(&self) -> Vec<Needed> {
        self.sql("SYSTEM FLUSH LOGS query_log").await;
        let sql = "SELECT toUInt64(memory_usage / 1000000) AS mb, substring(query, 1, 200) AS sql \
                   FROM system.query_log WHERE type != 'QueryStart' \
                   AND current_database = currentDatabase() \
                   AND query_kind = 'Select' AND query NOT LIKE 'SELECT right(toString(uuid)%' \
                   ORDER BY memory_usage DESC LIMIT 12";
        self.rows(sql).await
    }
}

/// ClickHouse needs more than twenty times the text for an insert, and gives it 1 GB.
#[tokio::test]
async fn large_events_that_come_together_are_stored_in_several_inserts() {
    let history = History::new("history_inserts").await;
    let event = |n: usize, size: usize| OldEvent {
        team_id: app_core::ids::TeamId(ONE),
        uuid: Uuid::now_v7(),
        event: "$ai_generation".into(),
        distinct_id: format!("user-{n}"),
        timestamp: chrono::Utc::now(),
        created_at: chrono::Utc::now(),
        properties: format!("{{\"n\":{n},\"text\":\"{}\"}}", "word ".repeat(size / 5)),
        elements_chain: String::new(),
        person_id: Uuid::now_v7(),
        person_created_at: chrono::Utc::now(),
        person_properties: "{}".into(),
        person_mode: app_core::persons::PersonMode::Full,
        historical_migration: false,
    };
    let large = (0..10).map(|n| event(n, 24 * MB));
    let events: Vec<OldEvent> = large.chain((0..20_000).map(|n| event(n, 2000))).collect();
    // The second time is a repeat, which stores nothing.
    for _ in 0..2 {
        let broken = app_ingest::import::import(&history.target, &events, "1").await;
        assert!(broken.unwrap().is_empty());
    }
    #[derive(Deserialize, Debug)]
    struct Count {
        count: u64,
    }
    let count: Vec<Count> = history.rows("SELECT count() AS count FROM events").await;
    assert_eq!(count[0].count, 20_010);
    history.sql("SYSTEM FLUSH LOGS query_log").await;
    let sql = "SELECT toUInt64(memory_usage / 1000000) AS mb, substring(query, 1, 30) AS sql \
               FROM system.query_log WHERE type != 'QueryStart' \
               AND current_database = currentDatabase() AND query LIKE 'INSERT INTO events%' \
               ORDER BY memory_usage DESC LIMIT 1";
    let most = history.rows::<Needed>(sql).await.remove(0);
    println!("INSERT {} MB", most.mb);
    assert!(most.mb < 700, "{most:?}");
    history.end().await;
}

/// The apps sent some of them here first, and we passed them on. Those are no history.
#[tokio::test]
async fn an_event_that_we_sent_there_is_never_left_out_silently() {
    let mut history = History::new("history_left_out_mirror").await;
    history
        .fixture
        .set("MIRROR_URL", "https://old.example.test");
    history.fixture.set("MIRROR_MARKER", "fixture-1");
    history.fixture.set("MIGRATE_LEAVE_OUT_EVENTS", "$pageview");
    history.live_events().await;
    history.report(&["check"]).await;
    for args in [["copy", "--events"], ["verify", "--events"]] {
        let (code, report) = history.report(&args).await;
        assert_eq!(code, 4, "{:#?}", findings(&report));
        for text in [
            "info events [environment 2, $pageview] left out on the user's order",
            // f05, which has that name.
            "blocker events [environment 2] we have sent them there, but they are not here",
        ] {
            assert!(has(&report, text), "{text}: {:#?}", findings(&report));
        }
    }
    let copied = history.copied(TWO).await;
    let direct = ids("f06 f07 f08 f09 f10");
    assert!(copied.is_disjoint(&direct), "{copied:?}");
    history.end().await;
}

/// Two kinds of events that the user does not want to have.
#[tokio::test]
async fn events_that_the_user_does_not_want_are_left_out_and_counted() {
    let mut history = History::new("history_left_out").await;
    let add = |name: &str, ids: &str, day: &str| {
        let rows = ids.split(' ').map(|id| {
            format!(
                "('00000000-0000-7000-8000-000000000{id}', '{name}', '{{}}', '{day} 10:00:00', 1, \
                 'alice', now(), '00000000-0000-4000-8000-000000000401', 'full', now(), now())"
            )
        });
        format!(
            "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
             created_at, person_id, person_mode, _timestamp, inserted_at) VALUES {};",
            rows.collect::<Vec<_>>().join(", ")
        )
    };
    let (log, bot) = ("app log", "bot gateway disconnected");
    history.source(
        &[
            add(log, "f01 f02 f03", "2026-03-01"),
            // The same event once more: one.
            add(log, "f03", "2026-03-01"),
            // A day with nothing else.
            add(log, "f04 f05", "2024-05-05"),
            add(bot, "f06 f07 f08", "2026-03-02"),
            add("app log of another kind", "f09", "2026-03-02"),
        ]
        .concat(),
    );
    let named = |report: &Value, (logs, bots): (u32, u32)| {
        for (name, count) in [(log, logs), (bot, bots)] {
            let text = format!(
                "info events [environment 1, {name}] left out on the user's order: \
                 MIGRATE_LEAVE_OUT_EVENTS has their name ({count})"
            );
            assert!(has(report, &text), "{text}: {:#?}", findings(report));
        }
    };
    let setting = "MIGRATE_LEAVE_OUT_EVENTS";
    history
        .fixture
        .set(setting, "app log, bot gateway disconnected,app  log");
    let (_, report) = history.report(&["check"]).await;
    let text = "warning events [app  log] is a name in MIGRATE_LEAVE_OUT_EVENTS that no event has";
    assert!(has(&report, text), "{:#?}", findings(&report));
    // `check` counts rows.
    let sum = |name: &str| {
        let start = format!("info events [environment 1, {name}] left out on the user's order");
        findings(&report).iter().any(|one| one.starts_with(&start))
    };
    assert!(sum(log) && sum(bot), "{:#?}", findings(&report));

    history
        .fixture
        .set(setting, "app log,bot gateway disconnected");
    history.report(&["check"]).await;
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    named(&report, (5, 3));
    let new = |all: BTreeSet<String>| -> Vec<String> {
        all.into_iter().filter(|id| id.starts_with('f')).collect()
    };
    assert_eq!(new(history.copied(ONE).await), ["f09"]);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    named(&report, (5, 3));

    // The user wants one of them after all: every day is copied again.
    history.fixture.set(setting, "app log");
    let run = history.fixture.run(&["copy", "--events"]).await;
    assert!(
        run.said.contains("all days are copied again"),
        "{}",
        run.said
    );
    let all = new(history.copied(ONE).await);
    assert_eq!(all, ["f06", "f07", "f08", "f09"]);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));

    // And then not: what is here stays, and is named.
    history
        .fixture
        .set(setting, "app log,bot gateway disconnected");
    history.report(&["copy", "--events"]).await;
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    named(&report, (5, 3));
    let text = "were copied before MIGRATE_LEAVE_OUT_EVENTS had their name";
    assert!(has(&report, text), "{:#?}", findings(&report));
    history.end().await;
}

/// On a server with little memory a large one must not stop the copy at the same place again.
#[tokio::test]
async fn large_ai_events_are_put_aside_and_come_later() {
    let mut history = History::new("history_aside").await;
    // Many small objects: as a tree of values they would need more than a gigabyte.
    let many = "'[' || repeat(repeat('{\"\":1},', 1500), 1000) || '\"phaiblob://v1/sha256/' || \
                repeat('0', 64) || '?mime=image%2Fpng&size=3\"]'";
    for (id, input) in [("a01", "'\"small\"'"), ("a02", many), ("a03", "'\"last\"'")] {
        history.source(&format!(
            "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
             created_at, person_id, person_mode, _timestamp, inserted_at) SELECT \
             '00000000-0000-7000-8000-000000000{id}', '$ai_generation', \
             '{{\"$ai_trace_id\":\"t\"}}', '2026-03-02 19:30:00', 1, 'alice', now(), \
             '00000000-0000-4000-8000-000000000401', 'full', now(), now(); \
             INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, \
             properties, trace_id, input, _timestamp) SELECT \
             '00000000-0000-7000-8000-000000000{id}', '$ai_generation', '2026-03-02 19:30:00', 1, \
             'alice', '{{}}', 't', {input}, now();"
        ));
    }
    #[derive(Deserialize, Debug, PartialEq)]
    struct Row {
        id: String,
        is_large: u8,
    }
    let all = async |history: &History| {
        let sql = format!(
            "SELECT right(toString(uuid), 3) AS id, toUInt8(length(properties) > 10000000) AS is_large \
             FROM events FINAL WHERE team_id = {ONE} AND event = '$ai_generation' AND startsWith(id, 'a0') ORDER BY id"
        );
        let rows = history.rows::<Row>(&sql).await.into_iter();
        rows.map(|row| (row.id, row.is_large)).collect::<Vec<_>>()
    };
    let one = |id: &str, is_large| (id.to_owned(), is_large);
    history.fixture.set("MIGRATE_LARGEST_AI_EVENT_MB", "5");
    let aside = "blocker events [environment 1] AI events larger than MIGRATE_LARGEST_AI_EVENT_MB";
    // It stays aside in a second run, and is named again.
    for _ in 0..2 {
        let run = history.fixture.run(&["copy", "--events"]).await;
        let name = "the AI event 00000000-0000-7000-8000-000000000a02 is put aside";
        assert!(run.said.contains(name), "{}", run.said);
        assert_eq!(all(&history).await, [one("a01", 0), one("a03", 0)]);
    }
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    assert!(has(&report, aside), "{:#?}", findings(&report));
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));

    history.fixture.unset("MIGRATE_LARGEST_AI_EVENT_MB");
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert!(!has(&report, aside), "{code}: {:#?}", findings(&report));
    let want = [one("a01", 0), one("a02", 1), one("a03", 0)];
    assert_eq!(all(&history).await, want);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert!([0, 3].contains(&code), "{:#?}", findings(&report));
    history.end().await;
}

/// How long a day with many large events takes, and what it needs. Not a normal test:
/// `LARGE_EVENTS=2000 cargo nextest run -p app-migrate --run-ignored only -E 'test(many_large)'`.
#[tokio::test]
#[ignore = "takes minutes, with 2,000 events most of an hour"]
async fn many_large_events_on_one_day() {
    let history = History::new("history_many_large").await;
    let count = std::env::var("LARGE_EVENTS").map_or(50, |count| count.parse::<u64>().unwrap());
    // From 1 to 25 MB, 7 on average. The source has the texts apart, so all are written in another way here.
    let ids = format!(
        "SELECT toUUID('00000000-0000-7000-8000-' || leftPad(toString(number), 12, '0')) AS id, \
         number, [1, 1, 2, 2, 3, 4, 6, 9, 15, 25][1 + number % 10] AS size FROM numbers({count})"
    );
    history.source(&format!(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) SELECT id, \
         '$ai_generation', '{{\"$ai_trace_id\": \"t' || toString(number) || '\"}}', \
         '2026-03-02 19:30:00', 1, 'alice', now(), '00000000-0000-4000-8000-000000000401', \
         'full', now(), now() FROM ({ids}); \
         INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, properties, \
         trace_id, input, _timestamp) SELECT id, '$ai_generation', '2026-03-02 19:30:00', 1, \
         'alice', '{{}}', 't' || toString(number), '[ {{\"role\": \"user\", \"content\": \"' || \
         repeat(repeat(leftPad(toString(number), 8, 'x'), 125), size * 1000) || '\"}} ]', now() \
         FROM ({ids}) SETTINGS max_block_size = 1, min_insert_block_size_rows = 1;"
    ));
    let began = std::time::Instant::now();
    let run = history.fixture.run(&["copy", "--events"]).await;
    println!("MANY copy: {:?}, {} MB", began.elapsed(), peak_memory());
    assert!([0, 3].contains(&run.code), "{}: {}", run.code, run.said);
    let began = std::time::Instant::now();
    let (code, report) = history.report(&["verify", "--events"]).await;
    println!("MANY verify: {:?}, {} MB", began.elapsed(), peak_memory());
    println!("MANY questions {:#?}", history.most_memory().await);
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
    history.end().await;
}

/// Together they are more than the copy holds in memory of what is here.
#[tokio::test]
async fn large_texts_that_expired_at_the_source_stay_here() {
    let history = History::new("history_ai_large").await;
    let ids = "SELECT toUUID('00000000-0000-7000-8000-000000000a1' || toString(number)) AS id, \
               number FROM numbers(10)";
    history.source(&format!(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) SELECT id, \
         '$ai_generation', '{{\"$ai_trace_id\":\"large\"}}', '2026-03-02 19:30:00', 1, 'alice', \
         now(), '00000000-0000-4000-8000-000000000401', 'full', now(), now() FROM ({ids}); \
         INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, properties, \
         trace_id, input, _timestamp) SELECT id, '$ai_generation', '2026-03-02 19:30:00', 1, \
         'alice', '{{}}', 'large', '\"' || repeat(repeat(toString(number), 1000), 25000) || '\"', now() \
         FROM ({ids}) SETTINGS max_block_size = 1;"
    ));
    // Small ones around them: only then does ClickHouse have to merge rows for `FINAL`, and
    // the large ones come into one block.
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) SELECT \
         toUUID('00000000-0000-7000-9000-' || leftPad(toString(number), 12, '0')), \
         '$ai_generation', '{\"$ai_model\":\"m\"}', '2026-03-02 19:30:00', 1, \
         'user-' || toString(number), now(), '00000000-0000-4000-8000-000000000401', 'full', \
         now(), now() FROM numbers(30000);",
    );
    #[derive(Deserialize, Debug, PartialEq)]
    struct Row {
        id: String,
        size: u64,
        hash: u64,
    }
    let all = async || {
        let sql = format!(
            "SELECT right(toString(uuid), 3) AS id, toUInt64(length(properties)) AS size, \
             cityHash64(properties) AS hash FROM events FINAL WHERE team_id = {ONE} \
             AND startsWith(id, 'a1') ORDER BY id"
        );
        history.rows::<Row>(&sql).await
    };
    let run = history.fixture.run(&["copy", "--events"]).await;
    assert!([0, 3].contains(&run.code), "{}: {}", run.code, run.said);
    let first = all().await;
    assert_eq!(first.len(), 10);
    // Both here and at the source some queries read all of it.
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
    // The new server is small, and gives a query 1 GB. An insert needs about half of that.
    let most = history.most_memory().await;
    println!("MOST MEMORY {most:#?}");
    assert!(most.iter().all(|one| one.mb < 500), "{most:#?}");
    // One of the large ones differs, and only that one is found.
    history.source(
        "INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, properties, \
         trace_id, input, _timestamp) SELECT toUUID('00000000-0000-7000-8000-000000000a13'), \
         '$ai_generation', '2026-03-02 19:30:00', 1, 'alice', '{}', 'large', '\"' || \
         repeat(repeat('x', 1000), 25000) || '\"', now() + 10;",
    );
    let (code, report) = history.report(&["verify", "--events"]).await;
    let text = "whose prompts, answers or files are not here as they are at the source (1)";
    assert!(has(&report, text), "{code}: {:#?}", findings(&report));
    history.source(
        "SYSTEM START MERGES sharded_ai_events; ALTER TABLE sharded_ai_events DELETE WHERE \
         startsWith(assumeNotNull(input), '\"xx') SETTINGS mutations_sync = 2;",
    );
    assert!(first.iter().all(|row| row.size > 25_000_000), "{first:?}");

    history.source(
        "SYSTEM START MERGES sharded_ai_events; ALTER TABLE sharded_ai_events DELETE WHERE 1 \
         SETTINGS mutations_sync = 2; INSERT INTO sharded_events (uuid, event, properties, \
         timestamp, team_id, distinct_id, created_at, person_id, person_mode, _timestamp, \
         inserted_at) VALUES ('00000000-0000-7000-8000-000000000b01', 'new', '{}', \
         '2026-03-02 19:30:00', 1, 'alice', now(), '00000000-0000-4000-8000-000000000401', \
         'full', now(), now());",
    );
    let run = history.fixture.run(&["copy", "--events"]).await;
    assert!(run.said.contains("2026-03-02"), "{}", run.said);
    assert_eq!(all().await, first);
    let peak = peak_memory();
    println!("PEAK {peak} MB");
    assert!(peak < 512, "{peak} MB");
    history.end().await;
}

#[tokio::test]
async fn the_end_waits_for_what_is_still_on_its_way() {
    let mut history = History::empty("history_end").await;
    history
        .fixture
        .set("MIRROR_URL", "https://old.example.test");
    history.fixture.set("MIRROR_MARKER", "end-1");
    history.fixture.set("MIGRATE_WAIT_SECONDS", "1");
    history.source(KEEP);
    let accept = async || {
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM migration_findings")
            .fetch_all(&history.fixture.target)
            .await
            .unwrap();
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let mut args = vec!["accept"];
        args.extend(ids.iter().map(String::as_str));
        assert_eq!(history.fixture.run(&args).await.code, 0);
    };
    history.fixture.run(&["check"]).await;
    accept().await;
    for args in [
        &["copy"][..],
        &["verify"],
        &["copy", "--events"],
        &["verify", "--events"],
        &["copy", "--recordings"],
        &["verify", "--recordings"],
    ] {
        let run = history.fixture.run(args).await;
        assert!([0, 3, 4].contains(&run.code), "{args:?}: {}", run.said);
    }
    accept().await;
    let ready = history.fixture.run(&["cutover"]).await;
    assert_eq!(ready.code, 0, "{}", ready.out);

    // Since then: an event that went there, one from here, and a recording from both.
    let store = history.recording_of_now();
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) SELECT \
         toUUID('00000000-0000-7000-8000-000000000' || id), 'last', properties, now(), 1, 'alice', \
         now(), toUUID('00000000-0000-4000-8000-000000000401'), 'full', now(), now() FROM \
         values('id String, properties String', ('b01', '{}'), ('b02', '{\"$mirrored_by\":\"end-1\"}'));",
    );
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    let end = history
        .fixture
        .run_until(&["cutover", "--finish"], move |line| {
            if line.contains("The copy is repeated") {
                let _ = tell.send(line.contains("recordings"));
            }
            false
        });
    // Ours arrive while it waits.
    let arrive = async {
        assert_eq!(told.recv().await, Some(true));
        assert!(
            app_core::migration::is_open(&history.fixture.target)
                .await
                .unwrap()
        );
        history
            .sql(
                "INSERT INTO replay_blocks (team_id, session_id, block_id, window_id, \
                 distinct_id, first_timestamp, last_timestamp, location, version, expires_at) \
                 VALUES (1, 'session-now', generateUUIDv4(), 'win-9', 'alice', \
                 fromUnixTimestamp64Milli(1760000000006), fromUnixTimestamp64Milli(1760000000006), \
                 'none', 5, now() + 1000000)",
            )
            .await;
        while told.recv().await == Some(true) {}
        history
            .sql(
                "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, version) \
                 VALUES (1, '00000000-0000-7000-8000-000000000b02', 'last', 'alice', now(), 5)",
            )
            .await;
        while told.recv().await.is_some() {}
    };
    let (end, ()) = tokio::join!(end, arrive);
    assert_eq!(end.code, 0, "{} {}", end.said, end.out);
    assert!(end.out.contains("The migration is finished"), "{}", end.out);
    assert!(!end.out.contains("STILL SEND"), "{}", end.out);
    assert!(
        !app_core::migration::is_open(&history.fixture.target)
            .await
            .unwrap()
    );
    let copied = history.copied(1).await;
    assert!(
        copied.contains("b01") && !copied.contains("b02"),
        "{copied:?}"
    );
    #[derive(Deserialize)]
    struct Row {
        events: u64,
    }
    let sql = "SELECT sum(event_count) AS events FROM replay_blocks FINAL \
               WHERE session_id = 'session-now' AND version = 0";
    assert_eq!(history.rows::<Row>(sql).await[0].events, 1);

    // A client that has not noticed yet: found while the end is repeated, and copied.
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) VALUES \
         ('00000000-0000-7000-8000-000000000b03', 'last', '{}', now(), 1, 'alice', now(), \
         '00000000-0000-4000-8000-000000000401', 'full', now() + 60, now() + 60)",
    );
    let end = history.fixture.run(&["cutover", "--finish"]).await;
    assert_eq!(end.code, 0, "{} {}", end.said, end.out);
    assert!(end.out.contains("STILL SEND"), "{}", end.out);
    assert!(history.copied(1).await.contains("b03"));
    drop(store);
    history.end().await;
}

/// What goes wrong at a real move, one after the other: each has to be found, the end has
/// to wait for it, and the next copy has to repair what it can.
#[tokio::test]
async fn planted_faults_in_events_are_found_and_repaired() {
    let history = History::new("history_faults").await;
    history.report(&["copy", "--events"]).await;
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    let one = |id: &str| format!("team_id = {ONE} AND endsWith(toString(uuid), '{id}')");
    let again = |id: &str, change: &str| {
        format!(
            "INSERT INTO events SELECT * REPLACE({change}) FROM events FINAL WHERE {}",
            one(id)
        )
    };
    let delete = |what: &str| format!("DELETE FROM events WHERE {what}");
    let missing = "events of the source that are not here";
    let only_here = "copied events that the source does not have";
    let changed = "events whose properties or elements are not here as they are";
    let faults: Vec<(&str, Vec<String>, &str, Option<String>)> = vec![
        ("missing", vec![delete(&one("e09"))], missing, None),
        (
            "a day without events",
            vec![delete(&format!(
                "team_id = {ONE} AND toDate(timestamp) = '2026-03-02'"
            ))],
            missing,
            None,
        ),
        (
            "doubled under another id",
            vec![again("e09", "'somebody else' AS distinct_id")],
            only_here,
            Some(delete("distinct_id = 'somebody else'")),
        ),
        (
            "doubled on a day that the source does not have",
            vec![again("e09", "timestamp - INTERVAL 40 DAY AS timestamp")],
            only_here,
            Some(delete(&format!(
                "{} AND timestamp < '2026-02-10'",
                one("e09")
            ))),
        ),
        (
            "doubled under a name that the source does not have",
            vec![again("e09", "'no such event' AS event")],
            only_here,
            Some(delete("event = 'no such event'")),
        ),
        (
            "a changed property",
            vec![again(
                "e01",
                r#"replaceOne(properties, '"pro"', '"free"') AS properties"#,
            )],
            changed,
            None,
        ),
        (
            "a changed property of an AI event",
            vec![again(
                "e13",
                "replaceOne(properties, 'example-model', 'other-model') AS properties",
            )],
            changed,
            None,
        ),
        (
            "a changed answer",
            vec![again(
                "e13",
                "replaceOne(properties, 'plain text', 'other text') AS properties",
            )],
            "whose prompts, answers or files are not here",
            None,
        ),
        (
            "another timezone on the same day",
            vec![again(
                "e09",
                "if(toHour(timestamp) < 12, timestamp + INTERVAL 2 HOUR, \
                 timestamp - INTERVAL 2 HOUR) AS timestamp",
            )],
            "events with another time here",
            None,
        ),
        (
            "another person",
            vec![again("e09", "generateUUIDv4() AS person_id")],
            "events with another person",
            None,
        ),
        (
            "merged into another person",
            vec![format!(
                "INSERT INTO person_overrides SELECT * REPLACE(generateUUIDv4() AS person_id) \
                 FROM person_overrides FINAL WHERE team_id = {ONE} AND distinct_id = 'anon-1'"
            )],
            "belong to another person here than after the merges",
            None,
        ),
    ];
    for (name, faults, text, repair) in faults {
        for sql in faults {
            history.sql(&sql).await;
        }
        let (code, report) = history.report(&["verify", "--events"]).await;
        assert!(has(&report, text), "{name}: {:#?}", findings(&report));
        assert_eq!(code, 4, "{name}");
        let open = history.fixture.run(&["cutover", "--finish"]).await;
        assert_eq!(open.code, 4, "{name}");
        let open = history.fixture.run(&["cutover"]).await.out;
        assert!(open.contains(text), "{name}: {open}");
        if let Some(sql) = repair {
            history.sql(&sql).await;
        }
        let run = history.fixture.run(&["copy", "--events"]).await;
        assert_eq!(run.code, 3, "{name}: {}", run.said);
        let (code, report) = history.report(&["verify", "--events"]).await;
        assert_eq!(code, 0, "{name} is not repaired: {:#?}", findings(&report));
    }

    // Shifted over midnight: missing on one day, too much on the other.
    history
        .sql(&again("e09", "timestamp + INTERVAL 1 DAY AS timestamp"))
        .await;
    history
        .sql(&delete(&format!(
            "{} AND toDate(timestamp) = '2026-03-02'",
            one("e09")
        )))
        .await;
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 4);
    assert!(
        has(&report, missing) && has(&report, only_here),
        "{:#?}",
        findings(&report)
    );
    history.end().await;
}

#[tokio::test]
async fn an_older_state_and_a_second_copy_do_no_harm() {
    let history = History::new("history_state").await;
    let count = async || {
        #[derive(Deserialize)]
        struct Count {
            count: u64,
        }
        let sql = "SELECT count() AS count FROM events FINAL";
        history.rows::<Count>(sql).await[0].count
    };
    // In the middle of the first copy somebody keeps the state, as in a backup.
    let run = history
        .fixture
        .run_until(&["copy", "--events"], |line| line.contains("2025-12-24"))
        .await;
    assert_eq!(run.code, 5, "{}", run.said);
    let target = &history.fixture.target;
    let keep = "CREATE TABLE kept_units AS SELECT * FROM migration_units";
    sqlx::query(keep).execute(target).await.unwrap();
    let (code, _) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3);
    let first = count().await;
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) VALUES \
         ('00000000-0000-7000-8000-000000000c01', 'late', '{}', '2026-03-01 07:00:00', 1, 'alice', \
         now(), '00000000-0000-4000-8000-000000000401', 'full', now(), now());",
    );
    let sql = "DELETE FROM migration_units; INSERT INTO migration_units SELECT * FROM kept_units";
    sqlx::raw_sql(sql).execute(target).await.unwrap();
    let open = history.fixture.run(&["cutover"]).await;
    assert!(open.out.contains("- events: "), "{}", open.out);

    // The second one starts while the first one is at work, and waits to note its progress.
    let mut hold = target.begin().await.unwrap();
    sqlx::raw_sql("LOCK TABLE migration_units IN SHARE MODE")
        .execute(&mut *hold)
        .await
        .unwrap();
    let second = async {
        let waits = "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted \
                     AND relation = 'migration_units'::regclass)";
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !sqlx::query_scalar::<_, bool>(waits)
            .fetch_one(target)
            .await
            .unwrap()
        {
            assert!(
                std::time::Instant::now() < limit,
                "the first copy never wrote"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let run = history.fixture.run(&["copy", "--events"]).await;
        hold.commit().await.unwrap();
        run
    };
    let first_copy = history.fixture.run(&["copy", "--events"]);
    let (copy, second) = tokio::join!(first_copy, second);
    assert_eq!(copy.code, 3, "{}", copy.said);
    assert_eq!(second.code, 1, "{}", second.said);
    assert!(!second.said.contains("events copied"), "{}", second.said);
    assert_eq!(count().await, first + 1);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    history.end().await;
}

/// Columns that older versions of PostHog do not have.
#[tokio::test]
async fn events_of_an_older_version() {
    let history = History::new("history_old").await;
    history.source(
        "SYSTEM START MERGES sharded_events; ALTER TABLE sharded_events DROP COLUMN inserted_at, \
         DROP COLUMN person_mode, DROP COLUMN historical_migration, DROP COLUMN is_deleted; \
         DROP TABLE sharded_ai_events SYNC;",
    );
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    history.end().await;
}

#[tokio::test]
async fn planted_faults_in_recordings_are_found_and_repaired() {
    let history = History::new("history_blocks").await;
    history.source(KEEP);
    let early = history.fixture.run(&["verify", "--recordings"]).await;
    assert_eq!(early.code, 1, "{}", early.said);
    history.report(&["copy", "--recordings"]).await;
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(open.contains("- recordings: 1 of "), "{open}");
    let (code, report) = history.report(&["verify", "--recordings"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    let table = &report["sections"][0]["tables"][0]["rows"][0];
    assert!(
        table[1].as_i64().unwrap() > 1 && table[2] == json!(0),
        "{table}"
    );
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(!open.contains("- recordings"), "{open}");

    #[derive(Deserialize)]
    struct Block {
        block_id: Uuid,
        location: String,
    }
    let blocks = "SELECT block_id, location FROM replay_blocks FINAL \
                  WHERE session_id = 'session-a' ORDER BY block_id";
    let missing = "or parts of them are not here";
    let expect = async |name: &str, text: &str| {
        let (code, report) = history.report(&["verify", "--recordings"]).await;
        assert!(has(&report, text), "{name}: {:#?}", findings(&report));
        assert_eq!(code, 4, "{name}");
        let open = history.fixture.run(&["cutover"]).await.out;
        assert!(open.contains(text), "{name}: {open}");
    };
    let repair = async |name: &str| {
        history.report(&["copy", "--recordings"]).await;
        let (code, report) = history.report(&["verify", "--recordings"]).await;
        assert_eq!(code, 0, "{name} is not repaired: {:#?}", findings(&report));
    };

    let right = history.recordings().await;
    let block = &history.rows::<Block>(blocks).await[0];
    let sql = format!(
        "DELETE FROM replay_blocks WHERE block_id = '{}'",
        block.block_id
    );
    history.sql(&sql).await;
    expect("a block is missing", missing).await;
    repair("a block").await;

    let file = |block: &Block| history.files.path().join("blobs").join(&block.location);
    let block = &history.rows::<Block>(blocks).await[0];
    std::fs::remove_file(file(block)).unwrap();
    expect("a file is missing", missing).await;
    repair("a file").await;

    // Damaged. The next copy brings it again, and the old one counts until then.
    let block = &history.rows::<Block>(blocks).await[0];
    let good = std::fs::read(file(block)).unwrap();
    let damaged: Vec<u8> = good.iter().map(|byte| byte ^ 0x55).collect();
    std::fs::write(file(block), damaged).unwrap();
    expect("a damaged file", "or their files here are damaged").await;
    repair("a damaged file").await;
    assert_eq!(history.recordings().await, right);

    // Other events than at the source, in a file that can be read.
    let block = &history.rows::<Block>(blocks).await[0];
    let other = "[\"win-1\",{\"type\":3,\"timestamp\":1760000000000,\"data\":{}}]\n";
    let other = zstd::encode_all(other.as_bytes(), 1).unwrap();
    std::fs::write(file(block), &other).unwrap();
    history
        .sql(&format!(
            "INSERT INTO replay_blocks SELECT * REPLACE (0 AS offset, {} AS length) \
             FROM replay_blocks FINAL WHERE block_id = '{}'",
            other.len(),
            block.block_id
        ))
        .await;
    expect("other events", "or their files here are damaged").await;
    repair("other events").await;
    assert_eq!(history.recordings().await, right);

    // Not here at the source: what was recorded here has the same name, and stays.
    let block = &history.rows::<Block>(blocks).await[0];
    std::fs::write(file(block), &other).unwrap();
    history
        .sql(&format!(
            "INSERT INTO replay_blocks SELECT * REPLACE (0 AS offset, {} AS length, 5 AS version, \
             toDateTime64('2020-01-01', 3) AS first_timestamp) \
             FROM replay_blocks FINAL WHERE block_id = '{}'",
            other.len(),
            block.block_id
        ))
        .await;
    history.report(&["verify", "--recordings"]).await;
    history.report(&["copy", "--recordings"]).await;
    #[derive(Deserialize, Debug, PartialEq)]
    struct Live {
        location: String,
        version: u64,
    }
    let live = format!(
        "SELECT location, version FROM replay_blocks FINAL WHERE block_id = '{}'",
        block.block_id
    );
    let live = history.rows::<Live>(&live).await;
    let want = Live {
        location: block.location.clone(),
        version: 5,
    };
    assert_eq!(live, [want]);
    assert_eq!(std::fs::read(file(block)).unwrap(), other);
    let sql = format!(
        "DELETE FROM replay_blocks WHERE block_id = '{}'",
        block.block_id
    );
    history.sql(&sql).await;
    history.report(&["verify", "--recordings"]).await;
    repair("the part of the source").await;

    // Deleted at the source after the copy.
    history.source(
        "INSERT INTO sharded_session_replay_events (session_id, team_id, min_first_timestamp, \
         max_last_timestamp, is_deleted) VALUES ('session-a', 1, now(), now(), 1);",
    );
    expect(
        "a deleted recording",
        "were deleted at the source, but are still here",
    )
    .await;
    history.end().await;
}

/// The jobs of the server that change stored events, and the deletes of the copy.
#[tokio::test]
async fn the_copy_and_the_jobs_of_the_server_do_not_disturb_each_other() {
    let history = History::new("history_jobs").await;
    let target = &history.fixture.target;
    // As `persons.fold_overrides` does, when it began before the migration was opened.
    let mut job = target.acquire().await.unwrap().detach();
    let lock = "SELECT pg_advisory_lock($1)";
    let lock = sqlx::query(lock).bind(0x6576_656e_7473_0001_i64);
    lock.execute(&mut job).await.unwrap();
    let waits = history
        .fixture
        .run_until(&["copy", "--events"], |line| {
            line.contains("waiting for a job")
        })
        .await;
    assert_eq!(waits.code, 5, "{}", waits.said);
    assert!(history.copied(ONE).await.is_empty());
    assert!(app_core::migration::is_open(target).await.unwrap());
    sqlx::Connection::close(job).await.unwrap();
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));

    // A delete that ClickHouse cannot do yet, since it is busy with a change of the
    // server, when the copy ends too early.
    let before = history.copied(ONE).await;
    assert!(before.contains("e09"), "{before:?}");
    history
        .fixture
        .sql(
            "INSERT INTO posthog_asyncdeletion VALUES \
             (60, 5, 1, '00000000-0000-7000-8000-000000000e09', now(), NULL)",
        )
        .await;
    history.sql("SYSTEM STOP MERGES events").await;
    let copy = history.fixture.run(&["copy", "--events"]);
    let copy = tokio::time::timeout(std::time::Duration::from_secs(20), copy).await;
    assert!(copy.is_err(), "the delete did not wait");
    history.sql("SYSTEM START MERGES events").await;
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let mut after = history.copied(ONE).await;
    assert!(!after.contains("e09"));
    after.insert("e09".into());
    assert_eq!(after, before);
    history.end().await;
}

/// Somebody deletes a person here while the copy is at work, and the job that deletes the
/// events is done, and has forgotten the ids, before they are copied.
#[tokio::test]
async fn events_of_a_person_that_was_deleted_here_do_not_come_back() {
    #[derive(Deserialize)]
    struct Id {
        id: String,
        events: u64,
    }
    let history = History::new("history_erased").await;
    let (code, _) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3);
    // A deletion does not cover events with a time after it, from a clock that was wrong.
    let ids = format!(
        "SELECT distinct_id AS id, count() AS events FROM events FINAL \
         WHERE team_id = {ONE} AND version = 0 AND timestamp <= now() \
         GROUP BY id ORDER BY events DESC, id"
    );
    let before: Vec<Id> = history.rows(&ids).await;
    let [erased, kept] = [&before[0], &before[1]];
    // Not the persons that these events are stored with.
    for (person, id, with_events) in [
        ("00000000-0000-4000-8000-0000000009a1", erased, true),
        ("00000000-0000-4000-8000-0000000009a2", kept, false),
    ] {
        sqlx::query(
            "INSERT INTO person_deletions \
             (team_id, person_uuid, delete_events, requested_at, events_deleted_at) \
             VALUES ($1, $2::uuid, $3, now(), now())",
        )
        .bind(ONE)
        .bind(person)
        .bind(with_events)
        .execute(&history.fixture.target)
        .await
        .unwrap();
        let (version, id) = (chrono::Utc::now().timestamp_micros(), &id.id);
        history
            .sql(&format!(
                "INSERT INTO person_overrides (team_id, distinct_id, person_id, version, \
                 is_deleted) VALUES ({ONE}, '{id}', '{person}', {version}, 1)"
            ))
            .await;
    }
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let after: Vec<Id> = history.rows(&ids).await;
    assert!(after.iter().all(|row| row.id != erased.id));
    assert_eq!(after.len(), before.len() - 1);
    let same = after.iter().find(|row| row.id == kept.id).unwrap();
    assert_eq!(same.events, kept.events);
    // Not as missing events either.
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert_eq!(code, 0, "{:#?}", findings(&report));
    history.end().await;
}

/// The same, but the id has come back and was merged since, so only its hash is left.
#[tokio::test]
async fn events_of_an_id_that_was_deleted_here_and_came_back_stay_away() {
    #[derive(Deserialize)]
    struct Id {
        id: String,
        early: u64,
        late: u64,
    }
    let history = History::new("history_hashes").await;
    history.source(
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, \
         created_at, person_id, person_mode, _timestamp, inserted_at) SELECT \
         toUUID(concat('00000000-0000-7000-8000-000000000d0', toString(number))), 'back', '{}', \
         toDateTime64('2026-02-01 00:00:00', 6, 'UTC') + INTERVAL number DAY AS at, 1, \
         'back@example.com', at, '00000000-0000-4000-8000-000000000401', 'full', at, at \
         FROM numbers(4);",
    );
    let target = &history.fixture.target;
    let secret = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let secrets = app_core::secrets::Secrets::new(secret).unwrap();
    let hash = secrets.erased_id_hash(app_core::ids::TeamId(ONE), "back@example.com");
    let erase = async || {
        sqlx::query("INSERT INTO erased_distinct_ids VALUES ($1, $2, '2026-02-02 12:00:00+00')")
            .bind(ONE)
            .bind(&hash[..])
            .execute(target)
            .await
            .unwrap();
    };
    let sql = format!(
        "SELECT distinct_id AS id, countIf(timestamp <= '2026-02-02 12:00:00') AS early, \
         countIf(timestamp > '2026-02-02 12:00:00') AS late \
         FROM events FINAL WHERE team_id = {ONE} AND version = 0 AND event = 'back' GROUP BY id"
    );
    // Known only after the events were copied.
    let (code, _) = history.report(&["copy", "--events"]).await;
    assert_eq!(code, 3);
    let all: Vec<Id> = history.rows(&sql).await;
    assert_eq!((all[0].early, all[0].late), (2, 2), "{}", all[0].id);
    erase().await;
    for _ in 0..2 {
        let (code, report) = history.report(&["copy", "--events"]).await;
        assert_eq!(code, 3, "{:#?}", findings(&report));
        let left: Vec<Id> = history.rows(&sql).await;
        assert_eq!((left[0].early, left[0].late), (0, 2));
        let (code, report) = history.report(&["verify", "--events"]).await;
        assert_eq!(code, 0, "{:#?}", findings(&report));
        // Known before the events are copied.
        history.sql("TRUNCATE TABLE events").await;
        sqlx::raw_sql("DELETE FROM migration_units")
            .execute(target)
            .await
            .unwrap();
    }
    history.end().await;
}

/// Anybody with a public token can send any text as an id. None of it may stop the copy, now
/// or at every later run.
#[tokio::test]
async fn hostile_ids_and_sizes_do_not_stop_the_copy() {
    let history = History::new("history_hostile").await;
    let event = "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, \
                 distinct_id, created_at, person_id, person_mode, _timestamp, inserted_at)";
    let person = "toUUID('00000000-0000-4000-8000-000000000401')";
    let id = |start: &str| {
        format!("toUUID(concat('{start}-0000-7000-8000-', leftPad(toString(number), 12, '0')))")
    };
    // An event and its texts have the same time, also if a second passes between the inserts.
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let now = format!("toDateTime({now})");
    let trace =
        "if(number < 3, repeat('%', 60000 + number), concat(repeat('%', 80), toString(number)))";
    history.source(&format!(
        "{event} SELECT {id}, '$ai_generation', concat('{{\"$ai_trace_id\":\"', {trace}, '\"}}'), \
         {now}, 1, 'alice', {now}, {person}, 'full', {now}, {now} FROM numbers(700); \
         INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, person_id, \
         properties, trace_id, input, _timestamp) SELECT {id}, '$ai_generation', {now}, 1, \
         'alice', {person}, '{{}}', {trace}, '\"kept\"', {now} FROM numbers(700);",
        id = id("a1a1a1a1")
    ));
    // Somebody with very many and very long ids was deleted here.
    let ids = "INSERT INTO person_deletions (team_id, person_uuid, distinct_ids, delete_events) \
               SELECT $1, gen_random_uuid(), array_agg(repeat('ü%''', 130) || n), true \
               FROM generate_series(1, 600) n";
    sqlx::query(ids)
        .bind(ONE)
        .execute(&history.fixture.target)
        .await
        .unwrap();
    // The event was on its way then: received before the delete, and stored after it.
    let long = "concat(repeat('ü%\\'', 130), '7')";
    history.source(&format!(
        "{event} SELECT toUUID('b1b1b1b1-0000-7000-8000-000000000001'), 'gone', '{{}}', \
         now() - 60, 1, {long}, now() - 60, generateUUIDv4(), 'full', now() + 5, now() + 5;"
    ));
    let ready = "INSERT INTO sessions_ready (ready_at) VALUES (now64(6, 'UTC'))";
    history.sql(ready).await;
    let (code, report) = history.report(&["copy", "--events"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
    #[derive(Deserialize)]
    struct Count {
        count: u64,
    }
    let count = async |sql: String| history.rows::<Count>(&sql).await[0].count;
    let texts = "SELECT count() AS count FROM events FINAL \
                 WHERE JSONExtractString(properties, '$ai_input') = 'kept'";
    assert_eq!(count(texts.into()).await, 700);
    // The server has to make the sessions again.
    let ready = "SELECT count() AS count FROM sessions_ready";
    assert_eq!(count(ready.into()).await, 0);
    let gone = "SELECT count() AS count FROM events FINAL WHERE event = 'gone'";
    assert_eq!(count(gone.into()).await, 0);
    let (code, report) = history.report(&["verify", "--events"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));

    // Recordings: ids that are no text or look like a path, and an app that logs too much.
    let session = |id: &str| {
        format!(
            "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
             min_first_timestamp, max_last_timestamp, event_count) SELECT {id}, 1, \
             unhex('ff61'), fromUnixTimestamp64Milli(1760000000000, 'UTC'), \
             fromUnixTimestamp64Milli(1760000000000, 'UTC'), 1;"
        )
    };
    history.source(&format!(
        "{}{}{} CREATE TABLE log_entries (team_id UInt64, log_source String, \
         log_source_id String, instance_id String, timestamp DateTime64(6, 'UTC'), \
         level String, message String) ENGINE = MergeTree \
         ORDER BY (team_id, log_source, log_source_id, timestamp); \
         INSERT INTO log_entries SELECT 1, 'session_replay', if(number % 2, 'session-a', \
         'session-b'), '', toDateTime64('2025-10-09 08:53:20', 6, 'UTC'), 'log', \
         toString(number) FROM numbers(410000);",
        session("'../../other'"),
        session("concat('a', unhex('ff'))"),
        session("repeat('long', 20000)")
    ));
    let (code, report) = history.report(&["copy", "--recordings"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
    for text in [
        "warning recordings [environment 1] cannot be stored here. They were not copied (2)",
        "warning recordings [environment 1 ids] cannot be stored here. They were not copied (1)",
        "50,000 lines of the console, or very long ones. Not all of them were copied (2)",
    ] {
        assert!(has(&report, text), "{text}: {:#?}", findings(&report));
    }
    let (code, report) = history.report(&["verify", "--recordings"]).await;
    assert!([0, 3].contains(&code), "{code}: {:#?}", findings(&report));
    history.end().await;
}

/// The tables of PostHog, less what is computed.
const OLD_LOGS: &str = "
CREATE TABLE logs32 (time_bucket DateTime MATERIALIZED toStartOfDay(timestamp), uuid String,
  team_id Int32, trace_id String, span_id String, trace_flags Int32, timestamp DateTime64(6),
  observed_timestamp DateTime64(6), body String, severity_text LowCardinality(String),
  severity_number Int32, service_name LowCardinality(String),
  resource_attributes Map(LowCardinality(String), String), instrumentation_scope String,
  event_name String, attributes_map_str Map(LowCardinality(String), String),
  original_expiry_timestamp DateTime64(6))
  ENGINE = MergeTree ORDER BY (team_id, time_bucket, service_name, timestamp);
CREATE TABLE logs34 AS logs32;
CREATE TABLE trace_spans (time_bucket DateTime MATERIALIZED toStartOfInterval(timestamp, toIntervalHour(4)),
  uuid String, team_id Int32, trace_id String, span_id String, parent_span_id String,
  trace_state String, name LowCardinality(String), kind Int8, flags UInt32,
  timestamp DateTime64(6), end_time DateTime64(6), observed_timestamp DateTime64(6),
  status_code Int16, service_name LowCardinality(String),
  resource_attributes Map(LowCardinality(String), String), instrumentation_scope String,
  attributes_map_str Map(LowCardinality(String), String), events Array(String),
  links Array(String))
  ENGINE = MergeTree ORDER BY (team_id, time_bucket, service_name, name, timestamp);
INSERT INTO logs34 (uuid, team_id, trace_id, span_id, timestamp, observed_timestamp, body,
  severity_text, severity_number, service_name, resource_attributes, instrumentation_scope,
  event_name, attributes_map_str)
  SELECT concat('00000000-0000-7000-8000-', leftPad(toString(number), 12, '0')), 1,
    'AQIDBAUGBwgJCgsMDQ4PEA==', 'AAAAAAAAAAA=',
    toStartOfDay(now('UTC')) - toIntervalHour(number % 72) + toIntervalMillisecond(number),
    now64() - INTERVAL 1 HOUR,
    concat('line ', toString(number)), 'info', 9, if(number % 3 = 0, 'mail', 'shop'),
    map('service.name', 'shop'), 'app@1', '', map('n__str', toString(number))
  FROM numbers(12000);
INSERT INTO logs32 SELECT * FROM logs34 WHERE body = 'line 5';
INSERT INTO logs34 (uuid, team_id, timestamp, observed_timestamp, body, service_name) VALUES
  ('00000000-0000-7000-8000-0000000000a1', 1, now64() - INTERVAL 40 DAY, now64() - INTERVAL 40 DAY, 'old', 'shop'),
  ('', 1, now64() - INTERVAL 1 DAY, now64() - INTERVAL 1 DAY, 'nameless', 'shop'),
  ('00000000-0000-7000-8000-0000000000a2', 1, now64() - INTERVAL 1 DAY, now64() - INTERVAL 1 DAY, unhex('41FF42'), 'odd'),
  ('00000000-0000-7000-8000-0000000000a3', 3, now64(), now64(), 'leaves', 'shop');
INSERT INTO trace_spans SELECT '00000000-0000-7000-8000-0000000000b1', 1, 'AQIDBAUGBwgJCgsMDQ4PEA==',
  'AQIDBAUGBwg=', 'odd', 'k=v', 'GET /', 2, 1, now64(6) - INTERVAL 1 DAY,
  now64(6) - INTERVAL 1 DAY + toIntervalMillisecond(1500), now64() - INTERVAL 1 DAY, 2, 'web',
  map('service.name', 'web'), 'http@2', map('http.status__str', '500'),
  ['{\"time_unix_nano\":1767225600000000000,\"name\":\"retry\",\"attributes\":{\"why\":\"\\\\\"slow\\\\\"\",\"n\":\"2\"},\"dropped_attributes_count\":0}', 'no json'],
  ['{\"trace_id\":\"AQIDBAUGBwgJCgsMDQ4PEA==\",\"span_id\":\"AQIDBAUGBwg=\",\"trace_state\":\"\",\"attributes\":{}}'];
";

#[derive(Deserialize, Debug, PartialEq)]
struct Sums {
    rows: u64,
    ids: u64,
}

impl History {
    async fn logs(&self, condition: &str) -> Sums {
        let sql = format!(
            "SELECT count() AS rows, uniqExact(uuid) AS ids FROM logs WHERE team_id = {ONE} \
             AND {condition}"
        );
        self.rows(&sql).await.remove(0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_and_spans_are_copied_once_and_compared() {
    let history = History::new("history_logs").await;
    history.source(OLD_LOGS);
    // Nobody has copied them: the end of the migration names them, and how many there are.
    let open = history.fixture.run(&["cutover"]).await.out;
    for text in [
        "Not copied yet:\n- logs: about 12003, of 4 days\n",
        "- logs: 1 more are older than the new project keeps them",
        "- spans: about 1, of 1 day\n",
        "`--finish` copies and compares them before it ends",
    ] {
        assert!(open.contains(text), "{text}: {open}");
    }
    assert!(!open.contains("Nothing is open"), "{open}");

    // Stopped after the first day that was stored.
    let run = history
        .fixture
        .run_until(&["copy", "--logs"], |line| line.contains(" logs"))
        .await;
    assert_eq!(run.code, 5, "{}", run.said);
    let some = history.logs("is_copy").await;
    assert!(some.rows > 0 && some.rows < 12_000, "{some:?}");
    let run = history.fixture.run(&["verify", "--logs"]).await;
    assert!(
        run.said.contains("the copy is not finished"),
        "{}",
        run.said
    );

    let (code, report) = history.report(&["copy", "--logs"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let all = Sums {
        rows: 12_001,
        ids: 12_001,
    };
    assert_eq!(history.logs("is_copy").await, all);
    for text in [
        "warning logs [environment 1] left out: older than the new project keeps them",
        "warning logs [environment 1] left out: rows without a valid id",
        "warning logs [environment 1] rows with bytes that are not text",
        "info logs [environment 1] rows that the source has twice, with the same id. They are here once (1)",
        "warning logs [environment 3] is being deleted at the source. Nothing of it is copied (1)",
        "warning spans [environment 1] rows with the id of a trace or a span that cannot be read. They were copied with zeros in its place (1)",
        "warning spans [environment 1] rows with an event or a link that is not a JSON object. They were copied with an empty one in its place (1)",
    ] {
        assert!(has(&report, text), "{text}: {:#?}", findings(&report));
    }
    #[derive(Deserialize)]
    struct Log {
        trace_id: String,
        span_id: String,
        service_name: String,
        attributes: BTreeMap<String, String>,
        days: i64,
    }
    let sql = "SELECT trace_id, span_id, service_name, attributes, \
               toInt64(dateDiff('second', timestamp, expires_at)) AS days FROM logs \
               WHERE body = 'line 7'";
    let log: Log = history.rows(sql).await.remove(0);
    assert_eq!(log.trace_id, "0102030405060708090A0B0C0D0E0F10");
    assert_eq!(
        (&*log.span_id, &*log.service_name),
        ("0000000000000000", "shop")
    );
    assert_eq!(log.attributes["n"], "7");
    assert_eq!(log.days / 86_400, 14);
    #[derive(Deserialize)]
    struct Trace {
        is_root_span: bool,
        duration_nano: u64,
        parent_span_id: String,
        events: String,
        links: String,
    }
    let sql = "SELECT is_root_span, duration_nano, parent_span_id, events, links FROM trace_spans";
    let span: Trace = history.rows(sql).await.remove(0);
    assert!(span.is_root_span && span.parent_span_id == "0000000000000000");
    assert_eq!(span.duration_nano / 100_000_000, 15);
    let events: Value = serde_json::from_str(&span.events).unwrap();
    assert_eq!(events[0]["attributes"], json!({"why": "slow", "n": "2"}));
    assert_eq!(events[0]["timestamp"], "2026-01-01T00:00:00+00:00");
    assert!(span.links.contains("0102030405060708090A0B0C0D0E0F10"));

    // The end of the migration waits for the comparison.
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(open.contains("- logs: 1 of "), "{open}");
    assert!(!open.contains("Not copied yet"), "{open}");
    let (code, report) = history.report(&["verify", "--logs"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    let open = history.fixture.run(&["cutover"]).await.out;
    assert!(!open.contains("- logs"), "{open}");
    let services = report["sections"][0]["tables"][1]["rows"]
        .as_array()
        .unwrap();
    assert!(
        services
            .iter()
            .any(|row| row[3] == "mail" && row[4] == row[5])
    );

    // One is lost here, one came late there.
    history.sql("DELETE FROM logs WHERE body = 'line 9'").await;
    let left = history.logs("is_copy").await;
    let named = history.logs("is_copy AND body LIKE 'line%'").await;
    let rows = &report["sections"][0]["tables"];
    assert_eq!((left.rows, named.rows), (12_000, 11_999), "{rows:#}");
    history.source(
        "INSERT INTO logs34 (uuid, team_id, timestamp, observed_timestamp, body, service_name) \
         VALUES ('00000000-0000-7000-8000-0000000000c1', 1, now64() - INTERVAL 1 DAY, \
         now64() + INTERVAL 1 MINUTE, 'late', 'shop');",
    );
    let (code, report) = history.report(&["verify", "--logs"]).await;
    assert_eq!(code, 4);
    let text = "logs [environment 1] rows of the source that are not here (1)";
    let rows = &report["sections"][0]["tables"];
    assert!(has(&report, text), "{:#?} {rows:#}", findings(&report));
    assert!(has(
        &report,
        "logs [environment 1] rows that have arrived at the source since"
    ));
    history.report(&["copy", "--logs"]).await;
    let all = Sums {
        rows: 12_002,
        ids: 12_002,
    };
    assert_eq!(history.logs("is_copy").await, all);
    // ClickHouse was killed when it knew the token of a page, and the rows were not in their
    // place. The next copy asks for the same page.
    history.sql("DELETE FROM logs WHERE is_copy").await;
    history.sql("DELETE FROM trace_spans WHERE is_copy").await;
    history.report(&["copy", "--logs"]).await;
    assert_eq!(history.logs("is_copy").await, all);
    let (code, report) = history.report(&["verify", "--logs"]).await;
    assert_eq!(code, 3, "{:#?}", findings(&report));
    history.end().await;
}

#[tokio::test]
async fn logs_that_we_have_sent_there_are_not_copied() {
    let mut history = History::new("history_logs_mirror").await;
    history
        .fixture
        .set("MIRROR_URL", "https://old.example.test");
    history.fixture.set("MIRROR_MARKER", "fixture-1");
    history.source(OLD_LOGS);
    history.source(
        "TRUNCATE TABLE logs34; TRUNCATE TABLE logs32; TRUNCATE TABLE trace_spans; \
         INSERT INTO logs34 (uuid, team_id, timestamp, observed_timestamp, body, \
         resource_attributes, attributes_map_str) SELECT \
         concat('00000000-0000-7000-8000-0000000000d', toString(number)), 1, \
         toStartOfDay(now('UTC')) - INTERVAL 1 DAY + toIntervalSecond(number), now64(), 'x', \
         map('$mirrored_by', if(number = 3, 'another', 'fixture-1')), \
         map('$mirrored_uuid__str', concat('00000000-0000-7000-8000-0000000000e', \
         toString(number))) FROM numbers(4);",
    );
    // The first in time, the second with another time, and the third not at all.
    history
        .sql(&format!(
            "INSERT INTO logs (team_id, uuid, timestamp, body, expires_at) SELECT {ONE}, \
             toUUID(concat('00000000-0000-7000-8000-0000000000e', toString(number))), \
             toStartOfDay(now('UTC')) - INTERVAL 1 DAY - toIntervalHour(number * 30), 'x', \
             now() + INTERVAL 14 DAY FROM numbers(2)"
        ))
        .await;
    let (code, report) = history.report(&["copy", "--logs"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    assert!(has(
        &report,
        "logs [environment 1] left out: we have sent them there (2)"
    ));
    assert!(has(
        &report,
        "[environment 1] we have sent them there, but they are not here"
    ));
    assert_eq!(history.logs("is_copy").await, Sums { rows: 1, ids: 1 });
    let (code, _) = history.report(&["verify", "--logs"]).await;
    assert_eq!(code, 4);

    // The way back says what stays here: not the two that were sent, and no copies.
    let back = history.fixture.run(&["rollback"]).await;
    let none = "Logs and traces that are only here:\n- none";
    assert!(back.out.contains(none), "{}", back.out);
    for (table, count) in [("logs", 3), ("trace_spans", 1)] {
        history
            .sql(&format!(
                "INSERT INTO {table} (team_id, uuid, timestamp, expires_at) SELECT {ONE}, \
                 generateUUIDv4(), toStartOfDay(now('UTC')) - INTERVAL 1 DAY, \
                 now() + INTERVAL 14 DAY FROM numbers({count})"
            ))
            .await;
    }
    let back = history.fixture.run(&["rollback"]).await;
    for text in [
        format!("- environment {ONE}: 3 logs, from "),
        format!("- environment {ONE}: 1 spans, from "),
        "STAYS HERE if you go back".into(),
        "It sends no logs and traces".into(),
    ] {
        assert!(back.out.contains(&text), "{text}: {}", back.out);
    }
    history.end().await;
}

/// The numbers and ids fit, but what is in the rows does not.
#[tokio::test]
async fn a_changed_log_or_span_is_found() {
    let history = History::new("history_logs_contents").await;
    history.source(OLD_LOGS);
    history.source(
        "TRUNCATE TABLE logs34; TRUNCATE TABLE logs32; \
         INSERT INTO logs34 (uuid, team_id, trace_id, span_id, timestamp, observed_timestamp, \
         body, severity_text, severity_number, service_name, resource_attributes, \
         attributes_map_str) SELECT concat('00000000-0000-7000-8000-0000000000f', \
         toString(number)), 1, 'AQIDBAUGBwgJCgsMDQ4PEA==', '', now64(6) - INTERVAL 1 DAY, \
         now64(6), 'it''s', 'info', 9, 'shop', map('host.name', 'a1'), \
         map('n__str', '440.0', 'list__str', '[1, 2]', 'empty__str', '') FROM numbers(3);",
    );
    let changed = "rows with another content than at the source";
    let (code, report) = history.report(&["copy", "--logs"]).await;
    assert!([0, 3, 4].contains(&code), "{:#?}", findings(&report));
    let (_, report) = history.report(&["verify", "--logs"]).await;
    assert!(!has(&report, changed), "{:#?}", findings(&report));
    let text = report.to_string();
    assert!(text.contains("Contents, by a sample of each day"), "{text}");

    for (table, change) in [
        (
            "logs",
            "attributes = mapUpdate(attributes, map('n', '440')) WHERE \
             uuid = '00000000-0000-7000-8000-0000000000f1'",
        ),
        (
            "trace_spans",
            "events = replace(events, 'slow', 'fast') WHERE true",
        ),
    ] {
        history
            .sql(&format!(
                "ALTER TABLE {table} UPDATE {change} AND team_id = {ONE} SETTINGS mutations_sync = 2"
            ))
            .await;
    }
    let (code, report) = history.report(&["verify", "--logs"]).await;
    assert_eq!(code, 4, "{:#?}", findings(&report));
    for what in ["logs", "spans"] {
        let text = format!("{what} [environment 1] {changed}, in a sample of each day (1)");
        assert!(has(&report, &text), "{text}: {:#?}", findings(&report));
    }
    let text = report.to_string();
    for field in ["attributes (1)", "events (1)"] {
        assert!(text.contains(field), "{field}: {text}");
    }
    history.end().await;
}
