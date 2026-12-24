//! The connections to the source: they cannot write, and pages lose no row.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use app_migrate::config::Config;
use app_migrate::progress::{
    Finding, MemoryProgress, Progress, Severity, TargetProgress, Unit, UnitId,
};
use app_migrate::source::paging::{EventCursor, EventPages, Keyset};
use app_migrate::source::{Gate, Source, SourceError};
use common::{Fixture, clickhouse};
use object_store::aws::AmazonS3Builder;
use object_store::{ObjectStoreExt as _, path::Path};
use serde::Deserialize;
use sqlx::Row as _;
use tokio_util::sync::CancellationToken;

async fn connect(fixture: &Fixture) -> Source {
    let config = Config::load(fixture.environment.clone(), None, None).unwrap();
    let gate = Gate::new(config.limits.clone(), CancellationToken::new(), |_| {});
    Source::connect(&config, gate).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn writes_are_refused_by_the_program_and_by_the_servers() {
    let fixture = Fixture::new("refuse").await;
    let source = connect(&fixture).await;
    for sql in [
        "DELETE FROM posthog_person",
        "SET x = 1",
        "TRUNCATE posthog_person",
    ] {
        let result = source.postgres.query(sql).rows().await;
        assert!(matches!(result, Err(SourceError::NotARead)), "{sql}");
        let result = source
            .clickhouse
            .query(sql)
            .all::<serde_json::Value>()
            .await;
        assert!(matches!(result, Err(SourceError::NotARead)), "{sql}");
    }
    // Looks like a read, and the login could do it.
    for sql in [
        "WITH x AS (DELETE FROM posthog_person RETURNING 1) SELECT count(*) FROM x",
        "SELECT nextval('django_migrations_id_seq')",
    ] {
        let result = source.postgres.query(sql).rows().await;
        let Err(SourceError::Refused { code, .. }) = &result else {
            panic!("{sql}: {:?}", result.err());
        };
        assert_eq!(code, "25006", "{sql}");
    }
    // Several statements at once.
    let result = source
        .postgres
        .query("SELECT 1; DELETE FROM posthog_person")
        .rows()
        .await;
    assert!(matches!(result, Err(SourceError::Refused { .. })));
    // Limits cannot be lifted by the text of a query.
    let sql = "SELECT 1 SETTINGS readonly = 0, max_threads = 64";
    let result = source
        .clickhouse
        .query(sql)
        .all::<serde_json::Value>()
        .await;
    assert!(
        matches!(&result, Err(SourceError::Refused { code, .. }) if code == "164"),
        "{result:?}"
    );
    // Postgres 15 lets this one through in a transaction that only reads, but every
    // transaction is rolled back.
    source
        .postgres
        .query("SELECT lo_create(0)::bigint")
        .rows()
        .await
        .unwrap();
    let left = source
        .postgres
        .query("SELECT count(*) FROM pg_largeobject_metadata");
    assert_eq!(left.scalar::<i64>().await.unwrap(), 0);
    let persons: i64 = source
        .postgres
        .query("SELECT count(*) FROM posthog_person")
        .scalar()
        .await
        .unwrap();
    assert_eq!(persons, 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_hold_no_values() {
    let fixture = Fixture::new("values").await;
    let source = connect(&fixture).await;
    let query = source
        .postgres
        .query("SELECT $1::text::int")
        .bind("alice@customer.test");
    let error = query.rows().await.unwrap_err().to_string();
    assert!(
        error.contains("22P02") && !error.contains("alice"),
        "{error}"
    );
    let query = source
        .clickhouse
        .query("SELECT toUInt8({text:String}) AS n")
        .param("text", "alice-secret");
    let error = query
        .all::<serde_json::Value>()
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("alice"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_query_ends() {
    let mut fixture = Fixture::new("slow").await;
    fixture.set("MIGRATE_QUERY_SECONDS", "1");
    let source = connect(&fixture).await;
    let slow = source
        .postgres
        .query("SELECT 1 FROM pg_sleep(30)")
        .rows()
        .await;
    assert!(matches!(slow, Err(SourceError::TimedOut { .. })));
    let slow = source
        .clickhouse
        .query("SELECT sum(cityHash64(number)) AS n FROM numbers(100000000000)");
    let slow = slow.all::<serde_json::Value>().await;
    assert!(
        matches!(slow, Err(SourceError::TimedOut { .. })),
        "{slow:?}"
    );
    // Would need much more than the limit for memory, and must not go to the disk.
    let large = source
        .clickhouse
        .query("SELECT count() AS n FROM (SELECT number FROM numbers(300000000) GROUP BY number)");
    let large = large.all::<serde_json::Value>().await;
    assert!(large.unwrap_err().is_limit());
}

#[derive(Deserialize, Debug)]
struct Event {
    uuid: String,
    plan: String,
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_of_any_size_hold_every_event_once() {
    let fixture = Fixture::new("pages").await;
    // One event in more versions than fit in a page, between others.
    clickhouse(
        &fixture.name,
        "INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, _timestamp) \
         SELECT '00000000-0000-7000-8000-000000000b01', 'many', concat('{\"plan\":\"', toString(number), '\"}'), \
         '2026-03-02 01:00:00', 1, 'alice', toDateTime('2026-03-02 01:00:00') + number FROM numbers(12);",
    );
    let source = connect(&fixture).await;
    let expected = clickhouse(
        &fixture.name,
        "SELECT count(), sum(cityHash64(uuid)) FROM (SELECT uuid FROM sharded_events WHERE team_id = 1 \
         GROUP BY toDate(timestamp), event, distinct_id, uuid)",
    );
    let count: usize = expected.split('\t').next().unwrap().parse().unwrap();
    for size in [2, 3, 7, 1000] {
        let pages = EventPages {
            table: "sharded_events".into(),
            columns: "toString(uuid) AS uuid, JSONExtractString(properties, 'plan') AS plan, \
                      event, toString(toDate(timestamp)) AS day, distinct_id"
                .into(),
            size,
            without: Vec::new(),
        };
        let mut seen = Vec::new();
        for day in pages.days(&source.clickhouse, 1).await.unwrap() {
            let mut cursor = EventCursor::default();
            loop {
                let page = pages
                    .page::<Event>(&source.clickhouse, 1, &day, &cursor)
                    .await
                    .unwrap();
                seen.extend(page.rows);
                let Some(next) = page.next else { break };
                assert_ne!(next, cursor, "no progress");
                cursor = next;
            }
        }
        assert_eq!(seen.len(), count, "page size {size}");
        let plan = |end: &str| {
            let mut found = seen.iter().filter(|event| event.uuid.ends_with(end));
            let plan = found.next().unwrap().plan.clone();
            assert!(found.next().is_none());
            plan
        };
        // The version with the highest _timestamp.
        assert_eq!(plan("e01"), "pro");
        assert_eq!(plan("b01"), "11");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn keyset_pages_go_on_from_a_saved_cursor() {
    let fixture = Fixture::new("keyset").await;
    let source = connect(&fixture).await;
    for size in [1, 2, 6, 100] {
        let key = [("team_id", "integer"), ("id", "bigint")];
        let pages = Keyset::new("posthog_person", &["id", "properties"], &key, size);
        let mut after = None;
        let mut ids = Vec::new();
        loop {
            let page = pages.page(&source.postgres, after.as_ref()).await.unwrap();
            ids.extend(page.rows.iter().map(|row| row.get::<i64, _>("id")));
            // As it is stored between two runs.
            let saved = serde_json::to_value(&page.next).unwrap();
            after = serde_json::from_value(saved).unwrap();
            if after.is_none() {
                break;
            }
        }
        assert_eq!(ids, [1, 2, 3, 4, 5, 6], "page size {size}");
    }
    let names = Keyset::new(
        "posthog_persondistinctid",
        &["distinct_id"],
        &[("distinct_id", "text")],
        2,
    )
    .only("team_id", "integer", 1);
    let (mut after, mut seen) = (None, BTreeSet::new());
    loop {
        let page = names.page(&source.postgres, after.as_ref()).await.unwrap();
        seen.extend(
            page.rows
                .iter()
                .map(|row| row.get::<String, _>("distinct_id")),
        );
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(seen.len(), 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_is_kept_the_same_way_in_both_stores() {
    let fixture = Fixture::new("progress").await;
    let stores: [Box<dyn Progress>; 2] = [
        Box::new(MemoryProgress::default()),
        Box::new(TargetProgress::new(fixture.target.clone(), "one")),
    ];
    for store in stores {
        let id = UnitId::new("events", "1/2026-03-01");
        assert_eq!(store.unit(&id).await.unwrap(), None);
        let finding = Finding {
            severity: Severity::Warning,
            entity: "events".into(),
            item: String::new(),
            reason: "is late".into(),
            count: 2,
            ids: None,
        };
        let unit = Unit {
            cursor: Some(serde_json::json!({"event": "x"})),
            read: 5,
            written: 3,
            skipped: 2,
            // Above the largest signed number.
            checksum: Some(u64::MAX),
            completed_at: None,
        };
        store
            .save(&id, &unit, "copy", std::slice::from_ref(&finding))
            .await
            .unwrap();
        store
            .save(&id, &unit, "copy", std::slice::from_ref(&finding))
            .await
            .unwrap();
        assert_eq!(store.unit(&id).await.unwrap(), Some(unit.clone()));
        let found = store.findings().await.unwrap();
        assert_eq!((found.len(), &found[0].finding), (1, &finding));
        assert_eq!(store.accept(&[found[0].id]).await.unwrap(), 1);
        // The same or less stays accepted, more does not.
        for (count, accepted) in [(2, true), (1, true), (4, false)] {
            let finding = Finding {
                count,
                ..finding.clone()
            };
            store.save(&id, &unit, "copy", &[finding]).await.unwrap();
            let found = store.findings().await.unwrap();
            assert_eq!(found[0].accepted_at.is_some(), accepted, "{count}");
            if !accepted {
                store.accept(&[found[0].id]).await.unwrap();
            }
        }
        let worse = Finding {
            severity: Severity::Blocker,
            count: 4,
            ..finding.clone()
        };
        store.save(&id, &unit, "copy", &[worse]).await.unwrap();
        assert!(store.findings().await.unwrap()[0].accepted_at.is_none());
        // It stays for as long as its unit is there, and until the step is done again.
        store.finish("copy").await.unwrap();
        assert_eq!(store.units("events").await.unwrap().len(), 1);
        store.forget(&["events"]).await.unwrap();
        assert!(store.units("events").await.unwrap().is_empty());
        store.finish("other").await.unwrap();
        assert_eq!(store.findings().await.unwrap().len(), 1);
        store.finish("copy").await.unwrap();
        assert!(store.findings().await.unwrap().is_empty());
    }
}

/// Real S3: listing in several pages, ranges, missing keys.
#[tokio::test(flavor = "multi_thread")]
async fn reads_from_an_s3_server() {
    common::start_s3();
    let mut fixture = Fixture::new("s3").await;
    let endpoint = format!("http://127.0.0.1:{}", common::s3_port());
    let bucket = "migrate-test";
    let http = reqwest::Client::new();
    let made = http
        .put(format!("{endpoint}/{bucket}"))
        .send()
        .await
        .unwrap();
    assert!(
        made.status().is_success() || made.status() == 409,
        "{}",
        made.status()
    );
    let writer = AmazonS3Builder::new()
        .with_endpoint(&endpoint)
        .with_bucket_name(bucket)
        .with_region("us-east-1")
        .with_allow_http(true)
        .with_access_key_id("any")
        .with_secret_access_key("any")
        .build()
        .unwrap();
    for n in 0..5 {
        let key = Path::from(format!("session_recordings/30d/{n}-aa"));
        let data = format!("0123456789-{n}").into_bytes();
        writer.put(&key, data.into()).await.unwrap();
    }
    fixture.set("MIGRATE_SOURCE_STORE_1_ENDPOINT", &endpoint);
    fixture.set("MIGRATE_SOURCE_STORE_1_BUCKETS", bucket);
    fixture.set("MIGRATE_SOURCE_STORE_1_ACCESS_KEY", "any");
    fixture.set("MIGRATE_SOURCE_STORE_1_SECRET_KEY", "any");
    let source = connect(&fixture).await;
    let store = &source.stores[0];
    let minute = Duration::from_secs(60);
    let all = store
        .list(bucket, "session_recordings", 100, minute)
        .await
        .unwrap();
    assert_eq!((all.objects.len(), all.cut), (5, false));
    assert_eq!(all.objects[0].size, 12);
    let some = store
        .list(bucket, "session_recordings", 3, minute)
        .await
        .unwrap();
    assert_eq!((some.objects.len(), some.cut), (3, true));
    let key = "session_recordings/30d/3-aa";
    assert_eq!(store.read(bucket, key, 8..12).await.unwrap(), "89-3");
    assert_eq!(store.size(bucket, key).await.unwrap(), Some(12));
    assert_eq!(
        store
            .size(bucket, "session_recordings/30d/9-aa")
            .await
            .unwrap(),
        None
    );
    let missing = store.read(bucket, "none", 0..1).await.unwrap_err();
    assert!(missing.to_string().contains("not found"), "{missing}");
}
