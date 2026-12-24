//! Batch exports into a store that checks keys and signatures: `tools/s3.sh`.

use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::Duration;

use futures::TryStreamExt as _;
use object_store::aws::AmazonS3Builder;
use object_store::{ObjectStore as _, ObjectStoreExt as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::export::{Credentials, Export, Written};

const STORE: &str = "127.0.0.1:22010";
const ROWS: u64 = 3000;

fn input(format: &str, address: &str) -> Value {
    json!({"name": format, "interval": "hour", "format": format, "bucket": "exports",
        "endpoint": format!("http://{address}"), "prefix": Uuid::new_v4().to_string(),
        "access_key_id": "test-key", "secret_access_key": "test-secret"})
}

async fn make(world: &World, format: &str, address: &str) -> Export {
    let made = world
        .ok("POST", "batch_exports", input(format, address))
        .await;
    row(world, made["id"].as_str().unwrap().parse().unwrap()).await
}

/// Events whose file has several parts, also when it is compressed.
async fn many(world: &World) {
    let sql = "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, \
        properties, person_id, person_properties, version) \
        SELECT {team:Int64}, generateUUIDv4(number), 'e', concat('ü\"', toString(number)), \
        now64(6) - number, now64(6), \
        concat('{\"a\":\"', base64Encode(randomString(6000)), '\"}'), \
        generateUUIDv4(number + 1000000), '{}', 1 FROM numbers({rows:UInt64})";
    let statement = world.context.clickhouse.statement(sql);
    let statement = statement.param("team", world.team.id).param("rows", ROWS);
    statement.execute().await.unwrap();
}

async fn write(world: &World, export: &Export) -> Result<Written, String> {
    let (now, day) = (Utc::now(), chrono::Duration::days(1));
    let stop = CancellationToken::new();
    export::write(
        &world.context,
        export,
        (now - day, now + day),
        export::PART_ROWS,
        &stop,
        &mut vec![],
    )
    .await
}

/// What is there, without a proxy in between: the names, and the content of the first.
async fn files(world: &World, export: &Export) -> (Vec<String>, Vec<u8>, String) {
    let credentials = Credentials::open(&world.context.secrets, export).unwrap();
    // The client of exports takes no answer as long as a file.
    let store = AmazonS3Builder::new()
        .with_bucket_name(&export.bucket)
        .with_endpoint(format!("http://{STORE}"))
        .with_allow_http(true)
        .with_access_key_id(credentials.access_key_id)
        .with_secret_access_key(credentials.secret_access_key)
        .build()
        .unwrap();
    let prefix = object_store::path::Path::parse(&export.prefix).unwrap();
    let found: Vec<_> = store.list(Some(&prefix)).try_collect().await.unwrap();
    let names = found.iter().map(|it| it.location.to_string()).collect();
    let Some(first) = found.first() else {
        return (names, vec![], String::new());
    };
    let content = store.get(&first.location).await.unwrap().bytes().await;
    let tag = first.e_tag.clone().unwrap_or_default();
    (names, content.unwrap().to_vec(), tag)
}

/// Reads the file with ClickHouse, and compares it with the events.
async fn is_complete(world: &World, export: &Export, content: Vec<u8>) {
    let clickhouse = &world.context.clickhouse;
    let table = format!("export_check_{}", Uuid::new_v4().simple());
    let run = async |sql: String| clickhouse.statement(sql).execute().await.unwrap();
    run(format!(
        "CREATE TABLE {table} (uuid String, event String, distinct_id String, \
         timestamp DateTime64(6, 'UTC'), received_at DateTime64(6, 'UTC'), properties String, \
         elements_chain String, person_id String, person_properties String, session_id String, \
         team_id Int64) ENGINE = Memory"
    ))
    .await;
    let (format, content) = match export.format.as_str() {
        "parquet" => ("Parquet", content),
        _ => {
            let mut lines = vec![];
            let mut reader = flate2::read::GzDecoder::new(content.as_slice());
            std::io::Read::read_to_end(&mut reader, &mut lines).unwrap();
            ("JSONEachRow", lines)
        }
    };
    let insert = clickhouse.statement(format!("INSERT INTO {table} FORMAT {format}"));
    let insert = insert.setting("date_time_input_format", "best_effort");
    let inserted = insert.insert(content.into(), None).await;
    let sums = |received: &str, from: &str| {
        format!(
            "SELECT count(), uniqExact(uuid), sum(cityHash64(toString(uuid), event, distinct_id, \
             toUnixTimestamp64Micro(toDateTime64(timestamp, 6, 'UTC')), \
             toUnixTimestamp64Micro(toDateTime64({received}, 6, 'UTC')), properties, \
             elements_chain, toString(person_id), person_properties, session_id, \
             toInt64(team_id))) FROM {from}"
        )
    };
    let events = format!("events WHERE team_id = {}", world.team.id);
    let wanted = run(sums("created_at", &events)).await;
    let found = run(sums("received_at", &table)).await;
    run(format!("DROP TABLE {table}")).await;
    inserted.unwrap();
    assert_eq!(found, wanted, "{}", export.format);
    assert!(wanted.starts_with(format!("{ROWS}\t{ROWS}\t").as_bytes()));
}

/// Two connections in front of the store that break after some bytes were sent to it.
struct Cable {
    address: String,
    left: Arc<AtomicU64>,
}

impl Cable {
    async fn new(bytes: u64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let left = Arc::new(AtomicU64::new(bytes));
        let rest = left.clone();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                if rest.load(SeqCst) > 0 {
                    tokio::spawn(carry(client, rest.clone()));
                }
            }
        });
        Self { address, left }
    }
}

async fn carry(client: TcpStream, left: Arc<AtomicU64>) {
    let store = TcpStream::connect(STORE).await.unwrap();
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_store, mut to_store) = store.into_split();
    let up = async {
        let mut part = vec![0; 1 << 16];
        while let Ok(length @ 1..) = from_client.read(&mut part).await {
            let used = left.try_update(SeqCst, SeqCst, |left| {
                Some(left.saturating_sub(length as u64))
            });
            if used.unwrap() <= length as u64 || to_store.write_all(&part[..length]).await.is_err()
            {
                break;
            }
        }
    };
    let down = tokio::io::copy(&mut from_store, &mut to_client);
    tokio::select! { () = up => {}, _ = down => {} }
}

#[tokio::test]
async fn both_formats_arrive_whole_and_only_once() {
    let world = World::new().await;
    many(&world).await;
    for format in ["parquet", "jsonl"] {
        let export = make(&world, format, STORE).await;
        let (from, to) = (hour(10), hour(11));
        let id = async || {
            let mut db = world.context.postgres.acquire().await.unwrap();
            let added = export::add_run(&world.context, &mut db, export.id, from, to, None).await;
            added.unwrap()
        };
        let empty = id().await;
        for _ in 0..2 {
            assert_eq!(id().await, empty);
            let stop = CancellationToken::new();
            let run = export::Run.run(&world.context, json!({"run": empty}), stop);
            run.await.unwrap();
        }
        // The run was asked for twice and done twice.
        let (names, ..) = files(&world, &export).await;
        assert_eq!(names.len(), 1, "{names:?}");
        let (from, to) = (hour(0), Utc::now() + chrono::Duration::days(2));
        let alone = make(&world, format, STORE).await;
        for _ in 0..2 {
            let stop = CancellationToken::new();
            let (most, names) = (export::PART_ROWS, &mut vec![]);
            let written = export::write(&world.context, &alone, (from, to), most, &stop, names);
            let written = written.await.unwrap();
            assert_eq!(written.rows, ROWS);
            assert!(written.bytes > 2 * (8 << 20), "{}", written.bytes);
        }
        let (names, content, tag) = files(&world, &alone).await;
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(tag.trim_matches('"').contains('-'), "not in parts: {tag}");
        is_complete(&world, &alone, content).await;
    }
}

#[tokio::test]
async fn a_store_that_breaks_off_leaves_no_half_file() {
    let world = World::new().await;
    many(&world).await;
    for format in ["parquet", "jsonl"] {
        let cable = Cable::new(10 << 20).await;
        let export = make(&world, format, &cable.address).await;
        let (from, to) = (hour(0), Utc::now() + chrono::Duration::days(2));
        let run = async || {
            let stop = CancellationToken::new();
            let (most, names) = (export::PART_ROWS, &mut vec![]);
            export::write(&world.context, &export, (from, to), most, &stop, names).await
        };
        let error = run().await.err().unwrap();
        assert!(error.contains("does not answer"), "{error}");
        assert_eq!(cable.left.load(SeqCst), 0, "it broke in the middle");
        assert!(files(&world, &export).await.0.is_empty(), "{format}");
        cable.left.store(u64::MAX, SeqCst);
        assert_eq!(run().await.unwrap().rows, ROWS);
        let (names, content, _) = files(&world, &export).await;
        assert_eq!(names.len(), 1);
        is_complete(&world, &export, content).await;
    }
}

#[tokio::test]
async fn wrong_keys_and_buckets_are_explained() {
    let world = World::new().await;
    for (field, value, words) in [
        ("access_key_id", "other", "InvalidAccessKeyId"),
        ("secret_access_key", "other", "SignatureDoesNotMatch"),
        // S3 says the same: this key may not see which buckets there are.
        ("bucket", "nothing-here", "AccessDenied"),
    ] {
        let mut new = input("jsonl", STORE);
        new[field] = value.into();
        let test = world.ok("POST", "batch_exports/test", new.clone()).await;
        assert_eq!(test["ok"], false, "{field}");
        let error = test["error"].as_str().unwrap();
        assert!(
            error.to_lowercase().contains(&words.to_lowercase()),
            "{error}"
        );
        let made = world.ok("POST", "batch_exports", new).await;
        let export = row(&world, made["id"].as_str().unwrap().parse().unwrap()).await;
        let error = write(&world, &export).await.err().unwrap();
        assert!(
            error.to_lowercase().contains(&words.to_lowercase()),
            "{error}"
        );
        assert!(!error.contains("test-secret") && !error.contains("Signature="));
    }
    let good = world
        .ok("POST", "batch_exports/test", input("jsonl", STORE))
        .await;
    assert_eq!(good, json!({"ok": true, "error": null}));
}

/// A store that starts an upload, takes no part of it, and must be told to forget it.
async fn slow_store() -> MockServer {
    let server = MockServer::start().await;
    let started = "<InitiateMultipartUploadResult><UploadId>u1</UploadId>\
        </InitiateMultipartUploadResult>";
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string(started))
        .mount(&server)
        .await;
    let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(60));
    Mock::given(method("PUT"))
        .respond_with(slow)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(wiremock::matchers::query_param("uploadId", "u1"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    server
}

/// Until the first part is on its way.
async fn has_begun(server: &MockServer) {
    loop {
        let requests = server.received_requests().await.unwrap();
        if requests.iter().any(|it| it.method.as_str() == "PUT") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_export_that_is_deleted_while_it_runs_stops() {
    let world = World::new().await;
    many(&world).await;
    let server = slow_store().await;
    let export = make(&world, "jsonl", &server.address().to_string()).await;
    let mut db = world.context.postgres.acquire().await.unwrap();
    let to = Utc::now() + chrono::Duration::days(1);
    let id = export::add_run(&world.context, &mut db, export.id, hour(0), to, None).await;
    let id = id.unwrap();
    let run = export::Run.run(&world.context, json!({"run": id}), CancellationToken::new());
    let path = format!("batch_exports/{}", export.id);
    let deleted = async {
        has_begun(&server).await;
        world.ok("DELETE", &path, Value::Null).await;
        std::time::Instant::now()
    };
    let (result, deleted) = tokio::join!(run, deleted);
    // Not an error, or it would be tried again. The store checks that its upload has ended.
    result.unwrap();
    assert!(deleted.elapsed() < Duration::from_secs(8));
    let state = sqlx::query_as("SELECT status, attempts FROM batch_export_runs WHERE id = $1");
    let state: (String, i32) = state.bind(id).fetch_one(&mut *db).await.unwrap();
    // It goes on if somebody restores the export.
    assert_eq!(state, ("waiting".to_owned(), 0));
}

/// Parts of a file that nobody finishes would stay in the store for ever.
#[tokio::test]
async fn a_server_that_stops_takes_its_parts_away() {
    let world = World::new().await;
    many(&world).await;
    let server = slow_store().await;
    let address = server.address().to_string();
    let export = make(&world, "jsonl", &address).await;
    let mut db = world.context.postgres.acquire().await.unwrap();
    let to = Utc::now() + chrono::Duration::days(1);
    let id = export::add_run(&world.context, &mut db, export.id, hour(0), to, None).await;
    let id = id.unwrap();
    let stop = CancellationToken::new();
    let run = export::Run.run(&world.context, json!({"run": id}), stop.clone());
    let begun = async {
        has_begun(&server).await;
        stop.cancel();
        std::time::Instant::now()
    };
    let (result, stopped) = tokio::join!(run, begun);
    assert!(matches!(result, Err(JobError::Retry(_))));
    assert!(stopped.elapsed() < Duration::from_secs(4));
    let path = format!("batch_exports/{}/runs", export.id);
    let page = world.ok("GET", &path, Value::Null).await;
    let run = &page["results"][0];
    assert_eq!(
        (&run["status"], &run["attempts"]),
        (&json!("waiting"), &json!(0))
    );
}
