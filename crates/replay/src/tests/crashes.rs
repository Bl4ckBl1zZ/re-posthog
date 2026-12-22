//! No loss and no duplicates, wherever the consumer stops.

use std::future::Future;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::pin::pin;
use std::process::{Child, Command, Stdio};
use std::task::Poll;

use futures::StreamExt;

use super::file_log::TestLog;
use super::*;
use crate::blob::DiskBlobs;
use crate::import::{ConsoleLog, import};

/// Polls `work` until it has stopped `count` times. `None`: it was not done yet.
pub async fn poll_times<T>(work: impl Future<Output = T>, mut count: usize) -> Option<T> {
    let mut work = pin!(work);
    std::future::poll_fn(|cx| match work.as_mut().poll(cx) {
        Poll::Ready(value) => Poll::Ready(Some(value)),
        Poll::Pending if count == 0 => Poll::Ready(None),
        Poll::Pending => {
            count -= 1;
            Poll::Pending
        }
    })
    .await
}

fn some_uploads(team: &Team, round: i64) -> Vec<CapturedReplay> {
    let part = |session, n: i64| {
        let time = now() + n;
        let text = format!("message {round} {n}");
        upload(
            team,
            session,
            &json!([click(time), console(time, "warn", &text)]),
        )
    };
    let mut uploads: Vec<_> = (0..6)
        .map(|n| part(["a", "b"][n as usize % 2], n))
        .collect();
    // The client sent one twice.
    uploads.push(uploads[2].clone());
    uploads
}

/// Everything is there, once.
async fn check(s: &Setup, uploads: &[CapturedReplay], place: &str) {
    let mut ids: Vec<_> = uploads.iter().map(|upload| upload.uuid).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut found: Vec<_> = s.rows().await.into_iter().map(|row| row.block_id).collect();
    found.sort_unstable();
    assert_eq!(found, ids, "blocks after {place}");
    assert_eq!(
        s.log_count().await,
        ids.len() as u64,
        "console logs after {place}"
    );
    s.check_files().await;
    for session in ["a", "b"] {
        let mut expected = std::collections::BTreeMap::new();
        for upload in uploads.iter().filter(|upload| upload.session_id == session) {
            expected.insert(upload.uuid, lines(upload));
        }
        let mut expected: Vec<_> = expected.into_values().flatten().collect();
        expected.sort_unstable();
        assert_eq!(s.played(session).await, expected, "{session} after {place}");
    }
}

/// Stops at each point where the work waits for something, with a new start after it.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_at_every_await() {
    let one = async |count: usize| {
        let s = setup().await;
        let uploads = some_uploads(&s.team, 0);
        s.append(&uploads).await;
        let work = async {
            let _ = poll_times(consumer::run(&s.context, FAST), count).await;
        };
        // Once everything is done, the consumer waits for good.
        let limited = tokio::time::timeout(Duration::from_millis(1500), work).await;
        s.drain().await;
        check(&s, &uploads, &format!("{count} polls")).await;
        limited.is_err()
    };
    let mut results = futures::stream::iter(0..200).map(one).buffered(6);
    let mut stopped = 0;
    while let Some(was_done) = results.next().await {
        if was_done {
            break;
        }
        stopped += 1;
    }
    println!("stopped at {stopped} points");
    assert!((15..200).contains(&stopped), "{stopped}");
}

const STEPS: [&str; 9] = [
    "before reading",
    "after prepare",
    "before the file",
    "after the file",
    "after the blocks",
    "after the console logs",
    "before commit",
    "after commit",
    // Never reached: the process runs until it is killed.
    "nothing",
];

fn start_child(directory: &Path, team: &Team, stop_at: &str) -> Child {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "tests::crashes::child",
            "--ignored",
            "--nocapture",
        ])
        .env("REPLAY_STOP_AT", stop_at)
        .env("REPLAY_TEST_DIRECTORY", directory)
        .env("REPLAY_TEST_TEAM", team.id.to_string())
        .stdout(Stdio::piped());
    command.spawn().unwrap()
}

/// Not a test: the process that is killed.
#[tokio::test]
#[ignore = "started by the other tests"]
async fn child() {
    let Ok(directory) = std::env::var("REPLAY_TEST_DIRECTORY") else {
        return;
    };
    let team = std::env::var("REPLAY_TEST_TEAM").unwrap().parse().unwrap();
    let mut team = testing::team(team);
    team.settings = with_console_logs();
    let context = on_disk(Path::new(&directory), team).await;
    println!("\nstarted");
    consumer::run(
        &context,
        Settings {
            batch_bytes: 3000,
            ..FAST
        },
    )
    .await;
}

async fn on_disk(directory: &Path, team: Team) -> Context {
    let mut context = testing::context_with(vec![team]);
    context.log = Arc::new(TestLog::open(directory).await);
    context.blobs = Arc::new(DiskBlobs::open(directory.join("blobs")).unwrap());
    context
}

async fn wait_for_line(child: &mut Child, wanted: String) {
    let output = child.stdout.take().unwrap();
    let wait = tokio::task::spawn_blocking(move || {
        let mut lines = BufReader::new(output).lines();
        assert!(
            lines.any(|line| line.unwrap() == wanted),
            "no line `{wanted}`"
        );
    });
    tokio::time::timeout(Duration::from_secs(30), wait)
        .await
        .unwrap()
        .unwrap();
}

async fn killed_setup(
    uploads: impl FnOnce(&Team) -> Vec<CapturedReplay>,
) -> (Setup, tempfile::TempDir, Vec<CapturedReplay>) {
    let mut s = setup().await;
    let uploads = uploads(&s.team);
    let directory = tempfile::tempdir().unwrap();
    let records = uploads
        .iter()
        .map(|upload| upload.encode().unwrap())
        .collect();
    TestLog::create(directory.path(), records).await;
    s.context.blobs = Arc::new(DiskBlobs::open(directory.path().join("blobs")).unwrap());
    (s, directory, uploads)
}

/// `kill -9` at every step of the first batch, then a new process.
#[tokio::test(flavor = "multi_thread")]
async fn killed_at_every_step() {
    let one = async |step: &'static str| {
        let (mut s, directory, uploads) = killed_setup(|team| some_uploads(team, 0)).await;
        let mut child = start_child(directory.path(), &s.team, step);
        let line = if step == "nothing" {
            "started".into()
        } else {
            format!("stopped at {step}")
        };
        wait_for_line(&mut child, line).await;
        child.kill().unwrap();
        child.wait().unwrap();
        s.context.log = Arc::new(TestLog::open(directory.path()).await);
        drain(
            &s.context,
            Settings {
                batch_bytes: 3000,
                ..FAST
            },
        )
        .await;
        check(&s, &uploads, step).await;
    };
    futures::stream::iter(STEPS)
        .for_each_concurrent(4, one)
        .await;
}

/// `kill -9` at random times, many times, during hundreds of batches.
#[tokio::test(flavor = "multi_thread")]
async fn killed_again_and_again() {
    let (mut s, directory, uploads) = killed_setup(|team| {
        (0..100)
            .flat_map(|round| some_uploads(team, round))
            .collect()
    })
    .await;
    let mut kills = 0;
    for round in 0..25_u64 {
        let mut child = start_child(directory.path(), &s.team, "nothing");
        wait_for_line(&mut child, "started".into()).await;
        // After some progress, so that a busy machine does not make this empty.
        let path = directory.path().join("position");
        let position = || std::fs::read_to_string(&path).unwrap_or_default();
        let committed = || position().split(' ').next().map(str::to_owned);
        let (before, begin) = (committed(), std::time::Instant::now());
        while committed() == before && begin.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // Different in each round, and spread evenly.
        tokio::time::sleep(Duration::from_micros(round * 7919 % 60_000)).await;
        child.kill().unwrap();
        child.wait().unwrap();
        kills += 1;
        let position = std::fs::read_to_string(directory.path().join("position")).unwrap();
        if position.starts_with(&format!("{} ", uploads.len())) {
            break;
        }
    }
    s.context.log = Arc::new(TestLog::open(directory.path()).await);
    let left = s
        .context
        .log
        .position(Stream::Replay, Consumer::Ingest)
        .await
        .unwrap();
    println!(
        "{kills} kills, {} of {} records done",
        left.committed,
        uploads.len()
    );
    assert!(kills > 10 && left.committed > 50);
    drain(
        &s.context,
        Settings {
            batch_bytes: 100_000,
            ..FAST
        },
    )
    .await;
    check(&s, &uploads, "many kills").await;
}

/// An import that ends anywhere and is repeated writes everything, once.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_dropped_at_every_await() {
    let one = async |count: usize| {
        let s = setup().await;
        let mut block = super::jobs::expiring(&s.team, "s", 900);
        block.console_logs = vec![ConsoleLog {
            timestamp: 1_600_000_000_000,
            level: "info",
            message: "m".into(),
        }];
        let first = import(&s.context, vec![block.clone()]);
        let is_done = poll_times(first, count).await.is_some();
        import(&s.context, vec![block]).await.unwrap();
        assert_eq!(
            (s.rows().await.len(), s.log_count().await),
            (1, 1),
            "{count}"
        );
        s.check_files().await;
        !is_done
    };
    let mut results = futures::stream::iter(0..200).map(one).buffered(6);
    let mut stopped = 0;
    while results.next().await == Some(true) {
        stopped += 1;
    }
    println!("stopped at {stopped} points");
    assert!((8..200).contains(&stopped), "{stopped}");
}
