//! A ClickHouse of our own, which can be killed and measured.

use std::process::Command;
use std::time::Duration;

use app_core::clickhouse::ClickHouse;
use app_core::config::Hidden;

pub struct Server {
    pub name: String,
    port: u16,
}

fn docker(arguments: &[&str]) -> String {
    let output = Command::new("docker").args(arguments).output().unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "docker {arguments:?}: {error}");
    String::from_utf8_lossy(&output.stdout).trim().into()
}

impl Server {
    /// `port` is one of the lane's.
    pub async fn start(port: u16, memory: &str, cpus: &str) -> Self {
        let name = format!("ingest-clickhouse-{port}");
        // Left over from a run that was killed.
        let _ = Command::new("docker").args(["rm", "-fv", &name]).output();
        let image = docker(&["ps", "--filter", "publish=18123", "--format", "{{.Image}}"]);
        docker(&[
            "run",
            "-d",
            "--name",
            &name,
            "--label",
            "job=rewrite",
            "--label",
            "lane=ingest",
            "--memory",
            memory,
            "--cpus",
            cpus,
            "-p",
            &format!("127.0.0.1:{port}:8123"),
            "-e",
            "CLICKHOUSE_USER=dev",
            "-e",
            "CLICKHOUSE_PASSWORD=dev",
            "--ulimit",
            "nofile=262144:262144",
            &image,
        ]);
        let server = Self { name, port };
        server.wait().await;
        server
    }

    pub async fn wait(&self) {
        for _ in 0..240 {
            if self
                .client("default")
                .statement("SELECT 1")
                .execute()
                .await
                .is_ok()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        panic!(
            "ClickHouse does not start: {}",
            docker(&["logs", "--tail", "20", &self.name])
        );
    }

    pub fn config(&self, database: &str) -> app_core::clickhouse::Config {
        app_core::clickhouse::Config {
            url: format!("http://127.0.0.1:{}", self.port),
            database: database.into(),
            user: "dev".into(),
            password: Hidden("dev".into()),
            read_only: false,
        }
    }

    pub fn client(&self, database: &str) -> ClickHouse {
        ClickHouse::new(self.config(database)).unwrap()
    }

    /// A client for a new database with the schema.
    pub async fn database(&self, name: &str) -> ClickHouse {
        let create = format!("CREATE DATABASE {name}");
        self.client("default")
            .statement(create)
            .execute()
            .await
            .unwrap();
        let client = self.client(name);
        let postgres = std::env::var("DATABASE_URL").unwrap();
        let postgres = sqlx::PgPool::connect_lazy(&postgres).unwrap();
        app_core::schema::migrate_clickhouse(&postgres, &client)
            .await
            .unwrap();
        client
    }

    pub fn kill(&self) {
        docker(&["kill", "--signal", "KILL", &self.name]);
    }

    pub fn start_again(&self) {
        docker(&["start", &self.name]);
    }

    /// Processor time since the start, in seconds, and memory in bytes.
    pub fn usage(&self) -> (f64, u64) {
        let read =
            |file: &str| docker(&["exec", &self.name, "cat", &format!("/sys/fs/cgroup/{file}")]);
        let cpu = read("cpu.stat");
        let micros = cpu
            .lines()
            .find_map(|line| line.strip_prefix("usage_usec "))
            .unwrap();
        // Without the page cache.
        let memory = read("memory.stat");
        let anonymous = memory
            .lines()
            .find_map(|line| line.strip_prefix("anon "))
            .unwrap();
        (
            micros.parse::<f64>().unwrap() / 1e6,
            anonymous.parse().unwrap(),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-fv", &self.name])
            .output();
    }
}
