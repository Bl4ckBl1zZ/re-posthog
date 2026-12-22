//! A PostHog source in real databases: Postgres 15.12, ClickHouse 26.3 and SeaweedFS
//! in containers of our own, with the fixtures loaded into a database per test.
//!
//! Needs Docker, and the lane's Postgres (`DATABASE_URL`) as target. The containers
//! have no volumes and stay for the next run; `dev lane-clean g` removes them.
#![allow(clippy::unwrap_used, dead_code)]

use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use app_migrate::cli::{self, Say};
use sqlx::{AssertSqlSafe, PgPool};
use tokio_util::sync::CancellationToken;

pub const PG_PORT: u16 = 20600;
pub const CH_PORT: u16 = 20601;
pub const S3_PORT: u16 = 20602;
/// Superusers, so that nothing but the tool itself keeps the source as it is.
pub const PASSWORD: &str = "fixtures-password";

pub fn root() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/migration"
    ))
}

fn docker(args: &[&str]) -> std::process::Output {
    let out = Command::new("docker").args(args).output();
    out.expect("these tests need Docker")
}

/// Starts a container once for all tests, which run in processes of their own.
fn container(name: &str, memory: &str, ready: &[&str], args: &[&str]) {
    let lock = File::create(std::env::temp_dir().join(format!("{name}.lock"))).unwrap();
    lock.lock().unwrap();
    let is_ready = || {
        let command = [&["exec", name][..], ready].concat();
        docker(&command).status.success()
    };
    if is_ready() {
        return;
    }
    let running = docker(&["inspect", "-f", "{{.State.Running}}", name]);
    if running.stdout.trim_ascii() != b"true" {
        docker(&["rm", "-f", name]);
        let labels = ["--label", "job=rewrite", "--label", "lane=g"];
        let start = [
            "run", "-d", "--name", name, "--memory", memory, "--cpus", "2",
        ];
        let out = docker(&[&start[..], &labels[..], args].concat());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{error}");
    }
    let start = Instant::now();
    while !is_ready() {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "{name} did not start"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}

const PG: &str = "rewrite-g-source-pg";
const CH: &str = "rewrite-g-source-ch";
const S3: &str = "rewrite-g-source-s3";

pub fn start_postgres() {
    let port = format!("127.0.0.1:{PG_PORT}:5432");
    let password = format!("POSTGRES_PASSWORD={PASSWORD}");
    let ready = ["psql", "-h", "127.0.0.1", "-U", "posthog", "-c", "select 1"];
    container(
        PG,
        "768m",
        &ready,
        &[
            "-p",
            &port,
            "--tmpfs",
            "/var/lib/postgresql/data",
            "-e",
            "POSTGRES_USER=posthog",
            "-e",
            &password,
            "postgres:15.12",
        ],
    );
}

pub fn start_clickhouse() {
    let port = format!("127.0.0.1:{CH_PORT}:8123");
    let password = format!("CLICKHOUSE_PASSWORD={PASSWORD}");
    let ready = [
        "clickhouse-client",
        "-u",
        "posthog",
        "--password",
        PASSWORD,
        "-q",
        "select 1",
    ];
    container(
        CH,
        "2g",
        &ready,
        &[
            "-p",
            &port,
            "--tmpfs",
            "/var/lib/clickhouse",
            "-e",
            "CLICKHOUSE_USER=posthog",
            "-e",
            &password,
            "-e",
            "CLICKHOUSE_DEFAULT_ACCESS_MANAGEMENT=1",
            "clickhouse/clickhouse-server:26.3",
        ],
    );
}

pub fn start_s3() {
    let port = format!("127.0.0.1:{S3_PORT}:8333");
    let ready = ["sh", "-c", "wget -q -O - http://127.0.0.1:8333/ >/dev/null"];
    container(
        S3,
        "512m",
        &ready,
        &[
            "-p",
            &port,
            "--tmpfs",
            "/data",
            "chrislusf/seaweedfs:latest",
            "server",
            "-s3",
            "-dir=/data",
            "-master.volumeSizeLimitMB=64",
        ],
    );
}

/// Runs SQL in the source ClickHouse. The client splits statements, also with `;`
/// inside of strings.
pub fn clickhouse(database: &str, sql: &str) -> String {
    let args = [
        "exec",
        "-i",
        CH,
        "clickhouse-client",
        "-u",
        "posthog",
        "--password",
        PASSWORD,
        "-d",
        database,
        "--multiquery",
    ];
    let mut child = Command::new("docker")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(sql.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap()
}

fn vectors() -> serde_json::Value {
    serde_json::from_str(&read("secrets/vectors.json")).unwrap()
}

/// One source and one target of a test.
pub struct Fixture {
    pub name: String,
    pub postgres: PgPool,
    pub target: PgPool,
    /// Settings of the tool. Tests change them.
    pub environment: Vec<(String, String)>,
}

/// What one run printed.
pub struct Run {
    pub code: u8,
    pub out: String,
    pub said: String,
}

impl Run {
    pub fn report(&self) -> serde_json::Value {
        serde_json::from_str(&self.out).unwrap_or_else(|_| panic!("{}\n{}", self.said, self.out))
    }
}

/// A finding of a JSON report as `severity entity [item] reason (count)`.
pub fn findings(report: &serde_json::Value) -> Vec<String> {
    let list = report["findings"].as_array().unwrap().iter();
    list.map(|f| {
        let text = |name: &str| f[name].as_str().unwrap_or_default().to_owned();
        format!(
            "{} {} [{}] {} ({})",
            text("severity"),
            text("entity"),
            text("item"),
            text("reason"),
            f["count"]
        )
    })
    .collect()
}

pub async fn pool(url: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(3)
        .connect(url)
        .await
        .unwrap()
}

impl Fixture {
    pub async fn new(name: &str) -> Self {
        start_postgres();
        start_clickhouse();
        let name = format!("t_{name}");
        let server = format!("postgres://posthog:{PASSWORD}@127.0.0.1:{PG_PORT}");
        let admin = pool(&format!("{server}/posthog")).await;
        for sql in [
            format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"),
            format!("CREATE DATABASE {name}"),
        ] {
            // Two databases cannot be made from the template at the same moment.
            let mut tries = 0;
            while let Err(error) = sqlx::raw_sql(AssertSqlSafe(sql.clone()))
                .execute(&admin)
                .await
            {
                tries += 1;
                assert!(tries < 50, "{error}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        let postgres = pool(&format!("{server}/{name}")).await;
        clickhouse(
            "default",
            &format!("DROP DATABASE IF EXISTS {name} SYNC; CREATE DATABASE {name};"),
        );
        // May write in its own database. The databases of the other tests stay hidden.
        clickhouse(
            &name,
            &format!(
                "CREATE USER OR REPLACE {name} IDENTIFIED BY '{PASSWORD}'; GRANT ALL ON {name}.* TO {name}; \
                 GRANT SELECT ON system.* TO {name};"
            ),
        );
        // Without a table it would stop the merges of all tests.
        let schema = read("clickhouse/schema.sql");
        let names = schema
            .split("CREATE TABLE ")
            .skip(1)
            .filter_map(|text| text.split(' ').next());
        let stop: String = names
            .map(|table| format!("SYSTEM STOP MERGES {table}; "))
            .collect();
        for file in ["schema", "data"] {
            let sql = read(&format!("postgres/{file}.sql"));
            sqlx::raw_sql(AssertSqlSafe(sql))
                .execute(&postgres)
                .await
                .unwrap();
            let sql = read(&format!("clickhouse/{file}.sql"));
            clickhouse(&name, &sql.replace("SYSTEM STOP MERGES;", &stop));
        }

        // The target is a schema of its own in the lane's database.
        let base = std::env::var("DATABASE_URL").expect("DATABASE_URL is the lane's Postgres");
        let lane = pool(&base).await;
        let schema = format!("migrate_{name}");
        let sql = format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}");
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&lane)
            .await
            .unwrap();
        let url = format!("{base}?options=-csearch_path%3D{schema}");
        let target = pool(&url).await;
        app_core::schema::migrate_postgres(&target).await.unwrap();

        let mut fixture = Self {
            environment: Vec::new(),
            postgres,
            target,
            name: name.clone(),
        };
        fixture.set("DATABASE_URL", &url);
        for name in [
            "CLICKHOUSE_URL",
            "CLICKHOUSE_USER",
            "CLICKHOUSE_PASSWORD",
            "CLICKHOUSE_DATABASE",
        ] {
            fixture.set(name, &std::env::var(name).unwrap());
        }
        fixture.set("PUBLIC_URL", "https://new.example.test");
        fixture.set("SECRET_KEY", "target-secret-key-that-is-not-the-old-one");
        fixture.set("MIGRATE_SOURCE_POSTGRES_URL", &format!("{server}/{name}"));
        fixture.set(
            "MIGRATE_SOURCE_CLICKHOUSE_URL",
            &format!("http://127.0.0.1:{CH_PORT}"),
        );
        fixture.set("MIGRATE_SOURCE_CLICKHOUSE_USER", &name);
        fixture.set("MIGRATE_SOURCE_CLICKHOUSE_PASSWORD", PASSWORD);
        fixture.set("MIGRATE_SOURCE_CLICKHOUSE_DATABASE", &name);
        for (n, store) in [(1, "seaweedfs"), (2, "minio")] {
            let path = root()
                .join("recordings/stores")
                .join(store)
                .canonicalize()
                .unwrap();
            fixture.set(&format!("MIGRATE_SOURCE_STORE_{n}_NAME"), store);
            fixture.set(
                &format!("MIGRATE_SOURCE_STORE_{n}_ENDPOINT"),
                &format!("file://{}", path.display()),
            );
        }
        fixture.set("MIGRATE_SOURCE_SITE_URL", "https://old.example.test");
        for (name, value) in vectors()["env"].as_object().unwrap() {
            fixture.set(&format!("MIGRATE_SOURCE_{name}"), value.as_str().unwrap());
        }
        // Other lanes work on this machine too, and its load says nothing here.
        fixture.set("MIGRATE_MAX_LOAD", "1000");
        fixture.set("MIGRATE_MAX_MERGES", "1000");
        fixture
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.unset(name);
        self.environment.push((name.into(), value.into()));
    }

    pub fn unset(&mut self, name: &str) {
        self.environment.retain(|(old, _)| old != name);
    }

    /// Changes the source, as a fork or an older version would differ.
    pub async fn sql(&self, sql: &str) {
        let sql = AssertSqlSafe(sql.to_owned());
        sqlx::raw_sql(sql).execute(&self.postgres).await.unwrap();
    }

    pub async fn run(&self, args: &[&str]) -> Run {
        self.run_until(args, |_| false).await
    }

    /// Interrupts the run when `stop` says so about a line of its progress.
    pub async fn run_until(
        &self,
        args: &[&str],
        stop: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Run {
        let cancel = CancellationToken::new();
        let said = Arc::new(Mutex::new(String::new()));
        let say: Say = Arc::new({
            let (said, cancel) = (said.clone(), cancel.clone());
            move |text| {
                let mut said = said.lock().unwrap();
                said.push_str(text);
                said.push('\n');
                if stop(text) {
                    cancel.cancel();
                }
            }
        });
        let mut out = Vec::new();
        let args = args.iter().map(|&arg| arg.to_owned()).collect();
        let code = cli::run(args, self.environment.clone(), &mut out, say, cancel).await;
        let said = said.lock().unwrap().clone();
        Run {
            code,
            out: String::from_utf8(out).unwrap(),
            said,
        }
    }

    pub async fn check(&self) -> serde_json::Value {
        self.run(&["check", "--format", "json"]).await.report()
    }
}
