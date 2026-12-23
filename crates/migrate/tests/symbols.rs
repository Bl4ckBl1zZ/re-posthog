//! Symbols that came along from PostHog are used for the next exception.
//!
//! The server reads symbols in a process of its own, which is the same program with another
//! argument. So this test has a `main` that can be both.
#![allow(clippy::unwrap_used, clippy::print_stdout)]

mod common;

use std::io::Write as _;
use std::process::ExitCode;
use std::sync::Arc;

use app_core::config::Config;
use app_core::ids::TeamId;
use app_errors::{Item, Outcome, Processor};
use common::Fixture;
use serde_json::{Value, json};
use uuid::Uuid;

const NAME: &str = "copied_symbols_are_used";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|arg| arg == name);
    if has(app_errors::READER) {
        return app_errors::read_source_map();
    }
    // What nextest asks. Without a harness the answers are ours.
    if has("--list") {
        if !has("--ignored") {
            println!("{NAME}: test");
        }
        return ExitCode::SUCCESS;
    }
    let mut filters = args.iter().filter(|arg| !arg.starts_with('-'));
    if filters.clone().next().is_some() && !filters.any(|filter| NAME.contains(filter.as_str())) {
        return ExitCode::SUCCESS;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all();
    let runtime = { runtime }.build().unwrap();
    runtime.block_on(copied_symbols_are_used());
    ExitCode::SUCCESS
}

/// As `posthog-cli` writes them, which PostHog stores without a change: name, version, kind,
/// compression.
fn packed(kind: u32, plain: &[u8]) -> Vec<u8> {
    let mut file = b"posthog_error_tracking".to_vec();
    file.extend(2u32.to_le_bytes());
    file.extend(kind.to_le_bytes());
    file.push(1);
    file.extend(zstd::encode_all(plain, 3).unwrap());
    file
}

const MAPPING: &str = "com.shop.Cart -> a.a:
# {\"id\":\"sourceFile\",\"fileName\":\"Cart.kt\"}
    1:1:void pay(int):42 -> a
";
const ANDROID: &str = "com.shop@1.0+1";
const HERMES: &str = "0195cccc-0000-7000-8000-00000000000a";
const IOS: &str = "4C4C4435-5555-3144-A1BD-6E8AEB8DBC48";

/// A program for iOS in an archive.
fn program() -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let options = zip::write::SimpleFileOptions::default();
    archive.start_file("dwarf", options).unwrap();
    let data = include_bytes!("../../errors/tests/symbols/shop.macho");
    archive.write_all(data).unwrap();
    archive.finish().unwrap().into_inner()
}

/// The last frame of a new exception.
async fn last_frame(processor: &Processor, properties: Value) -> Value {
    let items = [Item {
        uuid: Uuid::now_v7(),
        timestamp: chrono::Utc::now(),
        is_historical: false,
        properties: properties.to_string(),
    }];
    let outcome = processor
        .process(TeamId(1), &items)
        .await
        .unwrap()
        .remove(0);
    let Outcome::Stored(text) = outcome else {
        panic!("not stored with an issue: {properties}");
    };
    let event: Value = serde_json::from_str(&text).unwrap();
    let frames = &event["$exception_list"][0]["stacktrace"]["frames"];
    frames.as_array().unwrap().last().unwrap().clone()
}

fn events() -> [(&'static str, Value); 3] {
    let event = |lib: &str, frame: Value| {
        json!({"$lib": lib, "$exception_list": [{"type": "Error", "value": "x",
            "stacktrace": {"type": "raw", "frames": [frame]}}]})
    };
    let android = json!({"platform": "java", "module": "a.a", "function": "a",
        "filename": "SourceFile", "lineno": 1, "in_app": true, "map_id": ANDROID});
    let hermes = json!({"platform": "hermes", "function": "a", "filename": "main.jsbundle",
        "lineno": 1, "colno": 12, "in_app": true, "chunk_id": HERMES});
    let ios = json!({"platform": "apple", "module": "Shop", "in_app": true,
        "instruction_addr": "0x100000340", "image_addr": "0x100000000"});
    let mut ios = event("posthog-ios", ios);
    ios["$debug_images"] = json!([{"debug_id": IOS, "type": "macho", "image_addr": "0x100000000",
        "image_size": 0x8000, "arch": "arm64"}]);
    [
        ("pay", event("posthog-android", android)),
        ("checkout", event("posthog-react-native", hermes)),
        ("price", ios),
    ]
}

async fn copied_symbols_are_used() {
    let mut fixture = Fixture::new("symbols").await;
    let files = tempfile::tempdir().unwrap();
    let old = files.path().join("old/posthog/symbolsets");
    std::fs::create_dir_all(&old).unwrap();
    let hermes = json!({"version": 3, "sources": ["src/app.js"], "names": [],
        "sourcesContent": ["function checkout() {}"], "mappings": "AAAA",
        "x_facebook_sources": [[{"names": ["checkout"], "mappings": "AAA"}]]});
    std::fs::write(old.join("android"), packed(4, MAPPING.as_bytes())).unwrap();
    std::fs::write(old.join("hermes"), packed(3, hermes.to_string().as_bytes())).unwrap();
    // Old versions of posthog-cli stored the archive as it is.
    std::fs::write(old.join("ios"), program()).unwrap();
    let endpoint = format!("file://{}", files.path().join("old").display());
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "symbols");
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    fixture.set("MIGRATE_SOURCE_STORE_3_BUCKETS", "posthog");
    let data = files.path().join("new");
    fixture.set("DATA_DIR", data.to_str().unwrap());
    fixture
        .sql(&format!(
            "CREATE TABLE posthog_errortrackingsymbolset (id uuid PRIMARY KEY, team_id int, \
                 ref text, release_id uuid, storage_ptr text, content_hash text, \
                 failure_reason text, created_at timestamptz, last_used timestamptz); \
             INSERT INTO posthog_errortrackingsymbolset VALUES \
                 (gen_random_uuid(), 1, '{ANDROID}', NULL, 'symbolsets/android', 'a', NULL, \
                     '2025-01-01Z', NULL), \
                 (gen_random_uuid(), 1, '{HERMES}', NULL, 'symbolsets/hermes', 'b', NULL, \
                     '2025-01-01Z', NULL), \
                 (gen_random_uuid(), 1, '{IOS}', NULL, 'symbolsets/ios', 'c', NULL, \
                     '2025-01-01Z', NULL);"
        ))
        .await;

    for name in ["check", "copy"] {
        let run = Box::pin(fixture.run(&[name, "--format", "json"])).await;
        assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
        let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM migration_findings")
            .fetch_all(&fixture.target)
            .await
            .unwrap();
        let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        let mut args = vec!["accept"];
        args.extend(ids.iter().map(String::as_str));
        assert_eq!(fixture.run(&args).await.code, 0);
    }

    // Nothing of the old stores is there any more.
    std::fs::remove_dir_all(files.path().join("old")).unwrap();
    let config = Config::read(|name| {
        let mut all = fixture.environment.iter();
        all.find(|(known, _)| known == name)
            .map(|(_, value)| value.clone())
    });
    let config = config.unwrap();
    let mut context = app_core::testing::context();
    context.postgres = fixture.target.clone();
    context.blobs = app_replay::blob::open(&config).unwrap();
    context.config = Arc::new(config);
    let processor = Processor::new(context);
    for (name, event) in events() {
        let frame = last_frame(&processor, event).await;
        assert_eq!(frame["resolved_name"], name, "{frame}");
        assert_eq!(frame["resolved"], true, "{frame}");
    }

    // The proof that the names came from the copied symbols.
    sqlx::query("DELETE FROM error_symbol_sets")
        .execute(&fixture.target)
        .await
        .unwrap();
    let mut context = app_core::testing::context();
    context.postgres = fixture.target.clone();
    let processor = Processor::new(context);
    let [(name, android), ..] = events();
    let frame = last_frame(&processor, android).await;
    assert_ne!(frame["resolved_name"], name, "{frame}");
}
