//! Workers in processes of their own, which can be killed or frozen.
#![cfg(unix)]

use std::process::{Child, Command, Stdio};

use app_core::jobs::NewJob;
use tokio::time::sleep;

use super::support::*;
use crate::WorkerConfig;
use crate::store::JobState;

const SCHEMA: &str = "JOBS_TEST_SCHEMA";

fn config() -> WorkerConfig {
    WorkerConfig {
        lease: secs(3),
        poll: secs(1),
        retry_first: millis(1),
        ..WorkerConfig::default()
    }
}

/// Not a test: `spawn` runs this binary again with only this function.
#[tokio::test]
async fn child() {
    let Ok(schema) = std::env::var(SCHEMA) else {
        return;
    };
    let db = Db::existing(schema);
    let pool = db.pool.clone();
    let slow = handler("slow", move |_, _| {
        let pool = pool.clone();
        async move {
            let log = "INSERT INTO log (pid, event) VALUES ($1, $2)";
            let pid = i64::from(std::process::id());
            for event in ["start", "end"] {
                sqlx::query(log)
                    .bind(pid)
                    .bind(event)
                    .execute(&pool)
                    .await
                    .unwrap();
                sleep(secs(2)).await;
            }
            Ok(())
        }
    });
    start(&db.pool, vec![slow], config()).task.await.unwrap();
}

struct Process(Child);

impl Process {
    fn spawn(db: &Db) -> Self {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::process::child", "--nocapture"])
            .env(SCHEMA, &db.schema)
            .stdout(Stdio::null())
            .spawn();
        Self(child.unwrap())
    }

    fn signal(&self, signal: &str) {
        let pid = self.0.id().to_string();
        let status = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(status.success());
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn log(db: &Db) -> Vec<(i64, String)> {
    let log = sqlx::query_as("SELECT pid, event FROM log ORDER BY at");
    log.fetch_all(&db.pool).await.unwrap()
}

async fn setup() -> Db {
    let db = Db::new().await;
    db.sql("CREATE TABLE log (at timestamptz DEFAULT clock_timestamp(), pid bigint, event text)")
        .await;
    db
}

#[tokio::test]
async fn a_job_survives_kill_9_of_its_worker() {
    let db = setup().await;
    let first = Process::spawn(&db);
    db.enqueue(job("slow")).await;
    wait_until("it runs", async || log(&db).await.len() == 1).await;
    first.signal("-KILL");
    let killed = tokio::time::Instant::now();
    let second = Process::spawn(&db);
    let row = db.wait_for("slow", JobState::Done).await;
    assert!(killed.elapsed() > secs(1), "not before the lease ended");
    assert_eq!(row.attempt, 2);
    let (dead, alive) = (i64::from(first.0.id()), i64::from(second.0.id()));
    let expected = [(dead, "start"), (alive, "start"), (alive, "end")];
    assert_eq!(
        log(&db).await,
        expected.map(|(pid, event)| (pid, event.to_owned()))
    );
}

#[tokio::test]
async fn a_job_that_always_kills_its_worker_is_given_up() {
    let db = setup().await;
    db.enqueue(NewJob {
        max_attempts: 2,
        ..job("slow")
    })
    .await;
    for attempt in 1..=2 {
        let process = Process::spawn(&db);
        wait_until("it runs", async || log(&db).await.len() == attempt).await;
        process.signal("-KILL");
    }
    let _last = Process::spawn(&db);
    let row = db.wait_for("slow", JobState::Failed).await;
    assert_eq!(row.attempt, 2);
    assert_eq!(log(&db).await.len(), 2);
}

/// As when a virtual machine is suspended: the worker cannot notice that its
/// lease ends, and is in the middle of the job when it wakes up.
#[tokio::test]
async fn a_frozen_worker_cannot_finish_a_job_it_lost() {
    let db = setup().await;
    let first = Process::spawn(&db);
    db.enqueue(job("slow")).await;
    wait_until("it runs", async || log(&db).await.len() == 1).await;
    first.signal("-STOP");
    let second = Process::spawn(&db);
    wait_until("another has it", async || log(&db).await.len() == 2).await;
    first.signal("-CONT");
    // The first would end 2 seconds earlier than the second.
    sleep(secs(1)).await;
    let row = db.row("slow").await;
    assert_eq!((row.state, row.attempt), (JobState::Running, 2));
    let row = db.wait_for("slow", JobState::Done).await;
    assert_eq!(row.attempt, 2);
    let log = log(&db).await;
    assert!(log.contains(&(i64::from(second.0.id()), "end".to_owned())));
}
