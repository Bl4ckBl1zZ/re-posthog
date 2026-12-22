use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use app_core::jobs::{JobError, JobQueue as _, NewJob};
use serde_json::json;
use tokio::sync::{Semaphore, watch};
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

use super::support::*;
use crate::PgQueue;
use crate::store::{self, JobState, Outcome};
use crate::{SetupError, Worker, WorkerConfig};

fn config() -> WorkerConfig {
    WorkerConfig::default()
}

/// With a lease short enough to wait for.
fn short_lease() -> WorkerConfig {
    WorkerConfig {
        lease: secs(3),
        poll: secs(1),
        ..config()
    }
}

/// Counts how many run at the same time.
#[derive(Clone, Default)]
struct Parallel {
    now: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
}

struct Leave(Arc<AtomicUsize>);

impl Drop for Leave {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Parallel {
    /// Counts until the result is dropped, also when the job is aborted.
    fn enter(&self) -> Leave {
        self.total.fetch_add(1, Ordering::SeqCst);
        let now = self.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        Leave(self.now.clone())
    }

    fn most(&self) -> usize {
        self.most.load(Ordering::SeqCst)
    }

    fn total(&self) -> usize {
        self.total.load(Ordering::SeqCst)
    }

    fn now(&self) -> usize {
        self.now.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn setup_errors() {
    let db = Db::new().await;
    let new =
        |handlers| Worker::new(context(db.pool.clone()), handlers, config(), Arc::default()).err();
    let ok = |kind, every| scheduled(kind, every, async |_, _| Ok(()));
    let two = vec![ok("a", None), ok("a", None)];
    assert_eq!(new(two), Some(SetupError::DuplicateKind("a")));
    let zero = vec![ok("a", Some(Duration::ZERO))];
    assert_eq!(new(zero), Some(SetupError::Interval("a")));
    let never = vec![limited("a", 0, async |_, _| Ok(()))];
    assert_eq!(new(never), Some(SetupError::MaxParallel("a")));
}

/// The poll is a minute away, so the notification must do it.
#[tokio::test]
async fn a_new_job_starts_at_once() {
    let db = Db::new().await;
    let worker = start(&db.pool, vec![handler("a", async |_, _| Ok(()))], config());
    db.enqueue(job("a")).await;
    db.wait_for("a", JobState::Done).await;
    for _ in 0..5 {
        sleep(millis(100)).await;
        db.sql("DELETE FROM jobs WHERE kind = 'a'").await;
        let start = Instant::now();
        db.enqueue(job("a")).await;
        db.wait_for("a", JobState::Done).await;
        assert!(start.elapsed() < secs(2));
    }
    let metrics = worker.metrics.snapshot()["a"];
    assert_eq!(
        (metrics.started, metrics.done, metrics.running()),
        (6, 6, 0)
    );
    let text = worker.metrics.prometheus();
    assert!(
        text.contains("jobs_attempts_total{kind=\"a\",result=\"done\"} 6\n"),
        "{text}"
    );
    worker.stop().await;
}

#[tokio::test]
async fn a_job_added_without_a_notification_is_found_by_the_poll() {
    let db = Db::new().await;
    let config = WorkerConfig {
        poll: secs(1),
        ..config()
    };
    let worker = start(&db.pool, vec![handler("a", async |_, _| Ok(()))], config);
    db.wait_for("jobs.clean_up", JobState::Done).await;
    db.sql("INSERT INTO jobs (kind) VALUES ('a')").await;
    db.wait_for("a", JobState::Done).await;
    worker.stop().await;
}

#[tokio::test]
async fn panics_and_errors_do_not_stop_the_worker() {
    let db = Db::new().await;
    let handlers = vec![
        handler("panic", async |_, _| panic!("boom {}", 1)),
        handler("fatal", async |_, _| {
            Err(JobError::Fatal("bad input".into()))
        }),
        handler("retry", async |_, _| Err(JobError::Retry("not now".into()))),
        handler("ok", async |_, _| Ok(())),
    ];
    let worker = start(&db.pool, handlers, config());
    for kind in ["panic", "fatal", "retry"] {
        db.enqueue(NewJob {
            max_attempts: 2,
            ..job(kind)
        })
        .await;
    }
    let failed = db.wait_for("fatal", JobState::Failed).await;
    assert_eq!(
        (failed.attempt, failed.last_error.unwrap().as_str()),
        (1, "bad input")
    );
    for (kind, error) in [("panic", "Panic: boom 1"), ("retry", "not now")] {
        wait_until("first attempt", async || {
            db.row(kind).await.last_error.is_some()
        })
        .await;
        let row = db.row(kind).await;
        assert_eq!((row.state, row.attempt), (JobState::Ready, 1));
        assert_eq!(row.last_error.unwrap(), error);
    }
    db.advance(secs(10)).await;
    db.enqueue(job("ok")).await;
    db.wait_for("ok", JobState::Done).await;
    for kind in ["panic", "retry"] {
        assert_eq!(db.wait_for(kind, JobState::Failed).await.attempt, 2);
    }
    wait_until("metrics", async || {
        worker.metrics.snapshot()["panic"].failed == 1
    })
    .await;
    let metrics = worker.metrics.snapshot()["panic"];
    assert_eq!(
        (metrics.panicked, metrics.retried, metrics.failed),
        (2, 1, 1)
    );
    worker.stop().await;
}

#[tokio::test]
async fn a_job_longer_than_its_lease_runs_once() {
    let db = Db::new().await;
    let parallel = Parallel::default();
    let slow = || {
        let parallel = parallel.clone();
        handler("slow", move |_, _| {
            let running = parallel.enter();
            async move {
                sleep(secs(7)).await;
                drop(running);
                Ok(())
            }
        })
    };
    let workers = [(); 2].map(|()| start(&db.pool, vec![slow()], short_lease()));
    db.enqueue(job("slow")).await;
    let row = db.wait_for("slow", JobState::Done).await;
    assert_eq!((row.attempt, parallel.total(), parallel.most()), (1, 1, 1));
    for worker in workers {
        worker.stop().await;
    }
}

/// Handlers that use every shared connection must not cost the worker its leases.
#[tokio::test]
async fn leases_do_not_depend_on_the_shared_connections() {
    let db = Db::new().await;
    let pool = db.pool.clone();
    let greedy = handler("greedy", move |_, _| {
        let pool = pool.clone();
        async move {
            let sql = "SELECT pg_sleep(5)";
            let all = (0..10).map(|_| sqlx::query(sql).execute(&pool));
            let results = futures::future::join_all(all).await;
            assert!(results.iter().all(Result::is_ok));
            Ok(())
        }
    });
    db.enqueue(job("greedy")).await;
    let worker = start(&db.pool, vec![greedy], short_lease());
    assert_eq!(db.wait_for("greedy", JobState::Done).await.attempt, 1);
    worker.stop().await;
}

#[tokio::test]
async fn limits_for_all_jobs_and_per_kind() {
    let db = Db::new().await;
    let (all, one, other) = (
        Parallel::default(),
        Parallel::default(),
        Parallel::default(),
    );
    let gate = Arc::new(Semaphore::new(0));
    let counted = |kind, limit, own: &Parallel| {
        let (all, own, gate) = (all.clone(), own.clone(), gate.clone());
        limited(kind, limit, move |_, _| {
            let running = (all.enter(), own.enter());
            let gate = gate.clone();
            async move {
                gate.acquire().await.unwrap().forget();
                drop(running);
                Ok(())
            }
        })
    };
    db.sql(
        "INSERT INTO jobs (kind) SELECT 'one' FROM generate_series(1, 20);
            INSERT INTO jobs (kind) SELECT 'other' FROM generate_series(1, 20)",
    )
    .await;
    let config = WorkerConfig {
        max_parallel: 5,
        ..config()
    };
    let worker = start(
        &db.pool,
        vec![counted("one", 2, &one), counted("other", 4, &other)],
        config,
    );
    wait_until("full", async || all.now() == 5).await;
    gate.add_permits(40);
    wait_until("all done", async || all.total() == 40 && all.now() == 0).await;
    assert_eq!((all.most(), one.most()), (5, 2));
    assert!(other.most() <= 4);
    worker.stop().await;
}

#[tokio::test]
async fn failing_jobs_do_not_hold_up_others() {
    let db = Db::new().await;
    db.sql(
        "INSERT INTO jobs (kind, max_attempts)
            SELECT 'failing', 1000 FROM generate_series(1, 3000)",
    )
    .await;
    let handlers = vec![
        handler("failing", async |_, _| {
            sleep(millis(20)).await;
            Err(JobError::Retry("down".into()))
        }),
        handler("ok", async |_, _| Ok(())),
    ];
    // The failed jobs come back during the test.
    let backoff = WorkerConfig {
        retry_first: millis(100),
        retry_max: secs(1),
        ..config()
    };
    let worker = start(&db.pool, handlers, backoff);
    wait_until("busy", async || {
        worker
            .metrics
            .snapshot()
            .get("failing")
            .is_some_and(|kind| kind.retried > 20)
    })
    .await;
    for _ in 0..10 {
        let start = Instant::now();
        db.enqueue(job("ok")).await;
        db.wait_for("ok", JobState::Done).await;
        assert!(start.elapsed() < secs(2), "{:?}", start.elapsed());
        db.sql("DELETE FROM jobs WHERE kind = 'ok'").await;
    }
    let waiting = db
        .rows()
        .await
        .iter()
        .filter(|row| row.attempt == 0)
        .count();
    assert!(waiting > 100, "there was a queue the whole time");
    worker.stop().await;
}

#[tokio::test]
async fn a_healthy_job_gets_past_failing_ones_of_its_kind() {
    let db = Db::new().await;
    db.sql("INSERT INTO jobs (kind, payload) SELECT 'a', '1' FROM generate_series(1, 200)")
        .await;
    let mixed = handler("a", async |payload, _| {
        if payload == json!(1) {
            Err(JobError::Retry("down".into()))
        } else {
            Ok(())
        }
    });
    let worker = start(&db.pool, vec![mixed], config());
    db.enqueue(NewJob::new("a", json!(2))).await;
    wait_until("done", async || {
        db.rows()
            .await
            .iter()
            .any(|row| row.kind == "a" && row.state == JobState::Done)
    })
    .await;
    worker.stop().await;
}

#[tokio::test]
async fn cancelling_a_running_job_stops_it() {
    let db = Db::new().await;
    let parallel = Parallel::default();
    let seen = Arc::new(AtomicUsize::new(0));
    let polite = {
        let (parallel, seen) = (parallel.clone(), seen.clone());
        handler("polite", move |_, stop: CancellationToken| {
            let (running, seen) = (parallel.enter(), seen.clone());
            async move {
                stop.cancelled().await;
                seen.fetch_add(1, Ordering::SeqCst);
                drop(running);
                Err(JobError::Retry("stopping".into()))
            }
        })
    };
    let stubborn = {
        let parallel = parallel.clone();
        handler("stubborn", move |_, _| {
            let running = parallel.enter();
            async move {
                std::future::pending::<()>().await;
                drop(running);
                Ok(())
            }
        })
    };
    let config = WorkerConfig {
        lease: secs(12),
        ..config()
    };
    let worker = start(&db.pool, vec![polite, stubborn], config);
    for kind in ["polite", "stubborn"] {
        db.enqueue(job(kind)).await;
        db.wait_for(kind, JobState::Running).await;
    }
    wait_until("both run", async || parallel.now() == 2).await;
    let start = Instant::now();
    for kind in ["polite", "stubborn"] {
        store::cancel(&db.pool, db.row(kind).await.id)
            .await
            .unwrap();
    }
    wait_until("both stopped", async || parallel.now() == 0).await;
    // The stubborn one gets a sixth of the lease.
    assert!(start.elapsed() < secs(4), "{:?}", start.elapsed());
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    wait_until("both counted", async || {
        let kinds = worker.metrics.snapshot();
        kinds["polite"].failed == 1 && kinds["stubborn"].failed == 1
    })
    .await;
    for kind in ["polite", "stubborn"] {
        let row = db.row(kind).await;
        assert_eq!(
            (row.state, row.last_error.unwrap().as_str()),
            (JobState::Failed, "Cancelled.")
        );
    }
    worker.stop().await;
}

#[tokio::test]
async fn shutdown_hands_jobs_over_within_the_drain() {
    let db = Db::new().await;
    let handlers = || {
        vec![
            handler("polite", async |_, stop: CancellationToken| {
                stop.cancelled().await;
                Err(JobError::Retry("stopping".into()))
            }),
            handler("finishing", async |_, stop: CancellationToken| {
                stop.cancelled().await;
                sleep(millis(500)).await;
                Ok(())
            }),
            handler("stubborn", async |_, _| std::future::pending().await),
        ]
    };
    let kinds = ["polite", "finishing", "stubborn"];
    let first = start(&db.pool, handlers(), config());
    for kind in kinds {
        db.enqueue(job(kind)).await;
        db.wait_for(kind, JobState::Running).await;
    }
    let took = first.stop().await;
    assert!(took < millis(4500), "{took:?}");
    assert_eq!(db.row("finishing").await.state, JobState::Done);
    for kind in ["polite", "stubborn"] {
        let row = db.row(kind).await;
        assert_eq!(
            (row.state, row.attempt, row.max_attempts),
            (JobState::Ready, 1, 11)
        );
    }
    // An idle worker elsewhere takes them at once.
    let second = start(&db.pool, handlers(), config());
    for kind in ["polite", "stubborn"] {
        assert_eq!(db.wait_for(kind, JobState::Running).await.attempt, 2);
    }
    second.stop().await;
}

#[tokio::test]
async fn a_blocked_thread_does_not_hold_up_the_shutdown() {
    let db = Db::new().await;
    let blocking = handler("blocking", async |_, _| {
        std::thread::sleep(secs(6));
        Ok(())
    });
    db.enqueue(job("blocking")).await;
    // Another thread than the handler's.
    let took = std::thread::scope(|scope| {
        let run = scope.spawn(|| {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            let took = runtime.block_on(async {
                let db = Db::existing(db.schema.clone());
                let worker = start(&db.pool, vec![blocking], config());
                db.wait_for("blocking", JobState::Running).await;
                worker.stop().await
            });
            runtime.shutdown_background();
            took
        });
        run.join().unwrap()
    });
    assert!(took < millis(4800), "{took:?}");
    // It may still run, so its lease stays.
    assert_eq!(db.row("blocking").await.state, JobState::Running);
}

#[tokio::test]
async fn workers_schedule_each_interval_once() {
    let db = Db::new().await;
    let parallel = Parallel::default();
    let every = || {
        let parallel = parallel.clone();
        scheduled("every", Some(secs(3600)), move |payload, _| {
            assert_eq!(payload, json!({}));
            drop(parallel.enter());
            async { Ok(()) }
        })
    };
    let config = WorkerConfig {
        poll: millis(100),
        ..config()
    };
    let workers = [(); 3].map(|()| start(&db.pool, vec![every()], config.clone()));
    for run in 1..=4 {
        wait_until("next run", async || parallel.total() == run).await;
        sleep(millis(400)).await;
        assert_eq!(parallel.total(), run);
        // The last step is a downtime of ten intervals.
        db.advance(secs(if run == 3 { 36_000 } else { 3600 })).await;
    }
    for worker in workers {
        worker.stop().await;
    }
}

/// Triggers come all the time, also while the job runs. Nothing overlaps, and a
/// run starts after the last trigger.
#[tokio::test]
async fn jobs_with_one_key_never_overlap_and_no_trigger_is_lost() {
    let db = Db::new().await;
    let parallel = Parallel::default();
    // What the last trigger wrote, and what the last run saw.
    let (written, seen) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let work = || {
        let (parallel, written, seen) = (parallel.clone(), written.clone(), seen.clone());
        handler("work", move |_, _| {
            let running = parallel.enter();
            let (written, seen) = (written.clone(), seen.clone());
            async move {
                let value = written.load(Ordering::SeqCst);
                sleep(millis(rand::random_range(0..40))).await;
                drop(running);
                match rand::random_range(0..5) {
                    0 => return Err(JobError::Retry("bad luck".into())),
                    1 => panic!("very bad luck"),
                    _ => {}
                }
                seen.fetch_max(value, Ordering::SeqCst);
                Ok(())
            }
        })
    };
    let config = WorkerConfig {
        retry_first: millis(20),
        retry_max: millis(50),
        ..config()
    };
    let workers = [(); 4].map(|()| start(&db.pool, vec![work()], config.clone()));
    let new = || NewJob {
        unique_key: Some("k".into()),
        max_attempts: 1000,
        ..job("work")
    };
    for value in 1..=300 {
        written.store(value, Ordering::SeqCst);
        db.enqueue(new()).await;
        sleep(millis(rand::random_range(0..15))).await;
    }
    wait_until("the last trigger is done", async || {
        let rows = db.rows().await;
        rows.iter()
            .all(|row| row.kind != "work" || matches!(row.state, JobState::Done | JobState::Failed))
    })
    .await;
    assert_eq!(seen.load(Ordering::SeqCst), 300);
    assert_eq!(parallel.most(), 1);
    assert!(parallel.total() > 20);
    for worker in workers {
        worker.stop().await;
    }
}

/// The job waits already, and becomes due while a transaction that changes its data
/// is open. Running it then would miss the change.
#[tokio::test]
async fn a_waiting_job_does_not_run_before_the_data_is_committed() {
    let db = Db::new().await;
    db.sql("CREATE TABLE data (value bigint); INSERT INTO data VALUES (1)")
        .await;
    let seen = Arc::new(Mutex::new(vec![]));
    let read = {
        let (seen, pool) = (seen.clone(), db.pool.clone());
        handler("read", move |_, _| {
            let (seen, pool) = (seen.clone(), pool.clone());
            async move {
                let value = sqlx::query_scalar("SELECT value FROM data");
                let value: i64 = value.fetch_one(&pool).await.unwrap();
                seen.lock().unwrap().push(value);
                Ok(())
            }
        })
    };
    let proxy = Proxy::new().await;
    let worker = start(&proxy.pool(&db), vec![read], config());
    let queue = PgQueue(db.pool.clone());
    let new = || NewJob {
        unique_key: Some("k".into()),
        ..job("read")
    };
    db.sql("INSERT INTO jobs (kind, unique_key, run_at) VALUES ('read', 'k', now() + '1 hour')")
        .await;

    let mut transaction = db.pool.begin().await.unwrap();
    sqlx::query("UPDATE data SET value = 2")
        .execute(&mut *transaction)
        .await
        .unwrap();
    queue.enqueue_in(&mut transaction, new()).await.unwrap();
    db.advance(secs(3700)).await;
    // Makes the worker look.
    db.enqueue(job("unknown")).await;
    // First the clean-up runs, which the clock has made due.
    sleep(secs(1)).await;
    let before = proxy.count();
    sleep(secs(3)).await;
    assert!(seen.lock().unwrap().is_empty());
    assert!(proxy.count() - before < 40, "looks less and less often");
    transaction.commit().await.unwrap();
    db.wait_for("read", JobState::Done).await;
    assert_eq!(*seen.lock().unwrap(), [2]);
    worker.stop().await;
}

/// The first job ends in a worker that does not look for the next one.
#[tokio::test]
async fn an_idle_worker_hears_that_a_key_is_free() {
    let db = Db::new().await;
    let new = || NewJob {
        unique_key: Some("k".into()),
        ..job("work")
    };
    db.enqueue(new()).await;
    let first = db.claim("work", 1).await.remove(0);
    let worker = start(
        &db.pool,
        vec![handler("work", async |_, _| Ok(()))],
        config(),
    );
    db.enqueue(new()).await;
    db.wait_for("jobs.clean_up", JobState::Done).await;
    sleep(millis(500)).await;
    let key = (first.id, first.attempt);
    store::settle(&db.pool, key, &Outcome::Done, BACKOFF)
        .await
        .unwrap();
    let start = Instant::now();
    wait_until("second", async || {
        let rows = db.rows().await;
        rows.iter()
            .filter(|row| row.kind == "work")
            .all(|row| row.state == JobState::Done)
    })
    .await;
    assert!(start.elapsed() < secs(2));
    worker.stop().await;
}

/// The second job waits for the first, in whatever worker that is, and starts
/// without waiting for a poll.
#[tokio::test]
async fn the_next_job_with_a_key_starts_when_the_first_ends() {
    let db = Db::new().await;
    let gate = Arc::new(Semaphore::new(0));
    let work = || {
        let gate = gate.clone();
        handler("work", move |_, _| {
            let gate = gate.clone();
            async move {
                gate.acquire().await.unwrap().forget();
                Ok(())
            }
        })
    };
    let workers = [(); 2].map(|()| start(&db.pool, vec![work()], config()));
    let new = || NewJob {
        unique_key: Some("k".into()),
        ..job("work")
    };
    let states = async || {
        let rows = db.rows().await.into_iter().filter(|row| row.kind == "work");
        rows.map(|row| row.state).collect::<Vec<_>>()
    };
    db.enqueue(new()).await;
    db.wait_for("work", JobState::Running).await;
    db.enqueue(new()).await;
    sleep(millis(500)).await;
    assert_eq!(states().await, [JobState::Running, JobState::Ready]);
    let start = Instant::now();
    gate.add_permits(1);
    wait_until("second", async || {
        states().await == [JobState::Done, JobState::Running]
    })
    .await;
    assert!(start.elapsed() < secs(2));
    gate.add_permits(1);
    for worker in workers {
        worker.stop().await;
    }
}

/// The clocks of the processes do not matter, only that of the database.
#[tokio::test]
async fn the_database_clock_can_be_days_off() {
    for sign in ["", "-"] {
        let db = Db::new().await;
        let moved = format!("{sign}3 days");
        sqlx::query("UPDATE clock SET moved = $1::text::interval")
            .bind(moved)
            .execute(&db.pool)
            .await
            .unwrap();
        let parallel = Parallel::default();
        let slow = || {
            let parallel = parallel.clone();
            handler("slow", move |_, _| {
                let running = parallel.enter();
                async move {
                    sleep(secs(4)).await;
                    drop(running);
                    Ok(())
                }
            })
        };
        let workers = [(); 2].map(|()| start(&db.pool, vec![slow()], short_lease()));
        db.enqueue(job("slow")).await;
        let row = db.wait_for("slow", JobState::Done).await;
        assert_eq!((row.attempt, parallel.total()), (1, 1));
        for worker in workers {
            worker.stop().await;
        }
    }
}

#[tokio::test]
async fn a_short_loss_of_the_database_does_not_stop_a_job() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let slow = handler("slow", async |_, _| {
        sleep(secs(3)).await;
        Ok(())
    });
    let config = WorkerConfig {
        lease: secs(9),
        ..config()
    };
    let worker = start(&proxy.pool(&db), vec![slow], config);
    db.enqueue(job("slow")).await;
    db.wait_for("slow", JobState::Running).await;
    // Longer than the job, so that its result has to wait.
    proxy.cut();
    sleep(secs(4)).await;
    assert_eq!(db.row("slow").await.state, JobState::Running);
    proxy.restore();
    let row = db.wait_for("slow", JobState::Done).await;
    assert_eq!(row.attempt, 1);
    worker.stop().await;
}

#[tokio::test]
async fn a_long_loss_of_the_database_ends_the_job_before_another_worker_has_it() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let parallel = Parallel::default();
    let endless = || {
        let parallel = parallel.clone();
        handler("endless", move |_, _| {
            let running = parallel.enter();
            async move {
                std::future::pending::<()>().await;
                drop(running);
                Ok(())
            }
        })
    };
    let config = WorkerConfig {
        retry_first: millis(1),
        ..short_lease()
    };
    let cut_off = start(&proxy.pool(&db), vec![endless()], config.clone());
    db.enqueue(job("endless")).await;
    db.wait_for("endless", JobState::Running).await;
    let other = start(&db.pool, vec![endless()], config);
    proxy.cut();
    wait_until("the other worker has it", async || parallel.total() == 2).await;
    assert_eq!(parallel.most(), 1);
    assert_eq!(db.row("endless").await.attempt, 2);
    other.stop().await;
    // The first worker still works, and notifications reach it again.
    proxy.restore();
    wait_until("it is back", async || parallel.total() == 3).await;
    assert_eq!(parallel.most(), 1);
    cut_off.stop().await;
}

#[tokio::test]
async fn a_worker_starts_without_the_database_and_connects_later() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    proxy.cut();
    // The poll cannot help, so this also needs a new subscription.
    let config = WorkerConfig {
        poll: secs(600),
        ..config()
    };
    let worker = start(
        &proxy.pool(&db),
        vec![handler("a", async |_, _| Ok(()))],
        config,
    );
    sleep(millis(500)).await;
    db.enqueue(job("a")).await;
    proxy.restore();
    db.wait_for("a", JobState::Done).await;
    // The server ends the listening connection, as in a restart.
    let mut last = 0;
    for _ in 0..2 {
        wait_until("it listens again", async || {
            let pid = listener(&db).await;
            pid.is_some_and(|pid| std::mem::replace(&mut last, pid) != pid)
        })
        .await;
        db.sql("DELETE FROM jobs WHERE kind = 'a'").await;
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(last)
            .execute(&db.pool)
            .await
            .unwrap();
        db.enqueue(job("a")).await;
        db.wait_for("a", JobState::Done).await;
    }
    worker.stop().await;
}

/// The process of Postgres that listens for the worker of this test.
async fn listener(db: &Db) -> Option<i32> {
    sqlx::query_scalar(
        "SELECT pid FROM pg_stat_activity
         WHERE application_name = 'jobs' AND state = 'idle' AND query = 'LISTEN \"' || $1 || '\"'",
    )
    .bind(format!("jobs.{}", db.schema))
    .fetch_optional(&db.pool)
    .await
    .unwrap()
}

/// One look, and a check of the listening connection. `JOBS_IDLE_SECONDS=130` measures
/// the default settings instead.
#[tokio::test]
async fn an_idle_worker_makes_two_queries_per_poll() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let real = std::env::var("JOBS_IDLE_SECONDS")
        .ok()
        .map(|text| text.parse().unwrap());
    let config = match real {
        Some(_) => config(),
        None => WorkerConfig {
            poll: millis(500),
            ..config()
        },
    };
    let expected = 2 * real.map_or(10, |seconds: u64| seconds / 60);
    let time = real.map_or(secs(5), secs);
    let worker = start(
        &proxy.pool(&db),
        vec![handler("a", async |_, _| Ok(()))],
        config,
    );
    db.wait_for("jobs.clean_up", JobState::Done).await;
    // Waiting, but for a long time.
    db.sql("INSERT INTO jobs (kind, run_at) VALUES ('a', now() + '1 day')")
        .await;
    sleep(secs(1)).await;
    let before = proxy.count();
    sleep(time).await;
    let queries = proxy.count() - before;
    println!("{queries} queries in {time:?}");
    assert!(
        (expected - 3..=expected + 2).contains(&queries),
        "{queries}"
    );
    worker.stop().await;
}

/// Nothing to run although jobs are due: their kind is full or unknown here, or
/// their key is in use.
#[tokio::test]
async fn jobs_that_cannot_run_do_not_keep_the_worker_busy() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    db.sql(
        "INSERT INTO jobs (kind) SELECT 'full' FROM generate_series(1, 50);
            INSERT INTO jobs (kind) SELECT 'unknown' FROM generate_series(1, 50);
            INSERT INTO jobs (kind, unique_key, state, attempt, locked_until)
            VALUES ('key', 'k', 'running', 1, now() + '1 hour');
            INSERT INTO jobs (kind, unique_key) VALUES ('key', 'k')",
    )
    .await;
    let full = handler("full", async |_, _| std::future::pending().await);
    let config = WorkerConfig {
        drain: millis(100),
        ..config()
    };
    let key = handler("key", async |_, _| Ok(()));
    let worker = start(&proxy.pool(&db), vec![full, key], config);
    wait_until("full", async || {
        db.rows()
            .await
            .iter()
            .filter(|row| row.kind == "full" && row.lease.is_some())
            .count()
            == 4
    })
    .await;
    sleep(secs(1)).await;
    let before = proxy.count();
    sleep(secs(3)).await;
    assert!(proxy.count() - before <= 1);
    worker.stop().await;
}

/// Many jobs, several workers, connections that break all the time.
#[tokio::test]
async fn no_job_is_lost_or_run_twice_at_once_under_disturbance() {
    let db = Db::new().await;
    let running = Arc::new(Mutex::new(HashSet::new()));
    let overlaps = Arc::new(AtomicU64::new(0));
    let work = || {
        let (running, overlaps) = (running.clone(), overlaps.clone());
        handler("work", move |payload, _| {
            struct End(Arc<Mutex<HashSet<i64>>>, i64);
            impl Drop for End {
                fn drop(&mut self) {
                    self.0.lock().unwrap().remove(&self.1);
                }
            }
            let n = payload.as_i64().unwrap();
            if !running.lock().unwrap().insert(n) {
                overlaps.fetch_add(1, Ordering::SeqCst);
            }
            let end = End(running.clone(), n);
            async move {
                sleep(millis(rand::random_range(1..60))).await;
                drop(end);
                match rand::random_range(0..10) {
                    0 => Err(JobError::Retry("bad luck".into())),
                    1 => panic!("very bad luck"),
                    _ => Ok(()),
                }
            }
        })
    };
    db.sql(
        "INSERT INTO jobs (kind, payload, max_attempts)
            SELECT 'work', to_jsonb(n), 1000 FROM generate_series(1, 100) n",
    )
    .await;
    let config = WorkerConfig {
        lease: secs(2),
        retry_first: millis(10),
        retry_max: millis(100),
        ..short_lease()
    };
    let mut proxies = vec![];
    let mut workers = vec![];
    for _ in 0..3 {
        let proxy = Proxy::new().await;
        workers.push(start(&proxy.pool(&db), vec![work()], config.clone()));
        proxies.push(proxy);
    }
    let disturb = async {
        loop {
            let proxy = &proxies[rand::random_range(0..3)];
            proxy.cut();
            sleep(millis(rand::random_range(10..400))).await;
            proxy.restore();
            sleep(millis(300)).await;
        }
    };
    let done = async {
        loop {
            let left: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM jobs WHERE kind = 'work' AND state <> 'done'",
            )
            .fetch_one(&db.pool)
            .await
            .unwrap();
            if left == 0 {
                break;
            }
            sleep(millis(100)).await;
        }
    };
    tokio::select! {
        result = timeout(secs(60), done) => result.unwrap(),
        () = disturb => {}
    }
    assert_eq!(overlaps.load(Ordering::SeqCst), 0);
    for worker in workers {
        worker.stop().await;
    }
}

/// The server or a router vanished: the connections look alive, but nothing comes back.
#[tokio::test]
async fn connections_that_go_silent_are_given_up() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    // Each job waits until its round is over.
    let round = watch::Sender::new(0);
    let slow = {
        let round = round.clone();
        handler("slow", move |payload, _| {
            let mut round = round.subscribe();
            async move {
                let over = |round: &i64| Some(*round) >= payload.as_i64();
                round.wait_for(over).await.unwrap();
                Ok(())
            }
        })
    };
    let worker = start(&proxy.pool(&db), vec![slow], short_lease());
    // More often than the worker has connections, each time while a job needs them.
    for n in 1..=4 {
        db.enqueue(NewJob::new("slow", json!(n))).await;
        db.wait_for("slow", JobState::Running).await;
        proxy.stall();
        round.send_replace(n);
        db.wait_for("slow", JobState::Done).await;
        db.sql("DELETE FROM jobs WHERE kind = 'slow'").await;
    }
    worker.stop().await;
}

/// The network goes silent between the claim and its commit. Postgres does not notice,
/// and must not keep the job and its key locked.
#[tokio::test]
async fn a_claim_cut_off_before_its_commit_is_undone() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let ok = handler("a", async |_, _| Ok(()));
    let worker = start(&proxy.pool(&db), vec![ok], short_lease());
    db.wait_for("jobs.clean_up", JobState::Done).await;
    proxy.swallow_at(b"COMMIT");
    let new = || NewJob {
        unique_key: Some("k".into()),
        ..job("a")
    };
    db.enqueue(new()).await;
    wait_until("the commit is lost", async || proxy.stalled()).await;
    timeout(secs(10), db.enqueue(new()))
        .await
        .expect("the key is free again");
    wait_until("all done", async || {
        let rows = db.rows().await;
        rows.iter()
            .filter(|row| row.kind == "a")
            .all(|row| row.state == JobState::Done)
    })
    .await;
    worker.stop().await;
}

/// Without notifications every job would wait for the poll from then on.
#[tokio::test]
async fn a_silent_listening_connection_is_replaced() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let config = WorkerConfig {
        poll: secs(4),
        ..config()
    };
    let worker = start(
        &proxy.pool(&db),
        vec![handler("a", async |_, _| Ok(()))],
        config,
    );
    let mut last = 0;
    // More often than there are places for connections.
    for _ in 0..3 {
        wait_until("it listens", async || {
            let pid = listener(&db).await;
            pid.is_some_and(|pid| std::mem::replace(&mut last, pid) != pid)
        })
        .await;
        proxy.stall();
        // Its worker does not hear of this. Only so that we do not find it again.
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(last)
            .execute(&db.pool)
            .await
            .unwrap();
    }
    worker.stop().await;
}

/// The clock jumps, so the leases look ended to their own worker.
#[tokio::test]
async fn a_clock_jump_does_not_make_a_worker_take_its_own_job() {
    let db = Db::new().await;
    let parallel = Parallel::default();
    let slow = {
        let parallel = parallel.clone();
        handler("slow", move |_, _| {
            let running = parallel.enter();
            async move {
                sleep(secs(3)).await;
                drop(running);
                Ok(())
            }
        })
    };
    let config = WorkerConfig {
        retry_first: millis(1),
        ..config()
    };
    let worker = start(
        &db.pool,
        vec![slow, handler("other", async |_, _| Ok(()))],
        config,
    );
    db.enqueue(job("slow")).await;
    db.wait_for("slow", JobState::Running).await;
    db.advance(secs(3600)).await;
    // Makes the worker look.
    db.enqueue(job("other")).await;
    let row = db.wait_for("slow", JobState::Done).await;
    assert_eq!((row.attempt, parallel.total()), (1, 1));
    worker.stop().await;
}

/// Something is wrong with the jobs of schedules only.
#[tokio::test]
async fn jobs_start_although_schedules_fail() {
    let db = Db::new().await;
    db.sql(
        "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE 'no'; END $$;
         CREATE TRIGGER refuse BEFORE INSERT ON jobs FOR EACH ROW
             WHEN (NEW.unique_key = 'schedule') EXECUTE FUNCTION refuse()",
    )
    .await;
    let worker = start(&db.pool, vec![handler("a", async |_, _| Ok(()))], config());
    db.enqueue(job("a")).await;
    db.wait_for("a", JobState::Done).await;
    worker.stop().await;
}

/// The lease would be extended for as long as the transaction is open.
#[tokio::test]
async fn a_result_that_cannot_be_recorded_is_given_up() {
    let db = Db::new().await;
    let fail = Arc::new(Semaphore::new(0));
    let keyed = {
        let fail = fail.clone();
        handler("keyed", move |_, _| {
            let fail = fail.clone();
            async move {
                fail.acquire().await.unwrap().forget();
                Err(JobError::Retry("down".into()))
            }
        })
    };
    let worker = start(&db.pool, vec![keyed], short_lease());
    let new = || NewJob {
        unique_key: Some("k".into()),
        ..job("keyed")
    };
    db.enqueue(new()).await;
    db.wait_for("keyed", JobState::Running).await;
    let mut transaction = db.pool.begin().await.unwrap();
    PgQueue(db.pool.clone())
        .enqueue_in(&mut transaction, new())
        .await
        .unwrap();
    fail.add_permits(1);
    let start = Instant::now();
    wait_until("given up", async || {
        worker.metrics.snapshot()["keyed"].lost == 1
    })
    .await;
    // A lease is 3 seconds.
    assert!(start.elapsed() < millis(4500), "{:?}", start.elapsed());
    transaction.commit().await.unwrap();
    worker.stop().await;
}

/// Early enough for several more tries before the lease ends.
#[tokio::test]
async fn a_failed_renewal_is_tried_again_soon() {
    let db = Db::new().await;
    let endless = handler("endless", async |_, stop: CancellationToken| {
        stop.cancelled().await;
        Err(JobError::Retry("stopping".into()))
    });
    // Renewed after 4 seconds, and after a failure 1 second later instead of 4.
    let config = WorkerConfig {
        lease: secs(12),
        ..config()
    };
    let worker = start(&db.pool, vec![endless], config);
    db.enqueue(job("endless")).await;
    db.wait_for("endless", JobState::Running).await;
    let mut transaction = db.pool.begin().await.unwrap();
    let lock = "SELECT locked_until FROM jobs WHERE kind = 'endless' FOR UPDATE";
    let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(lock)
        .fetch_one(&mut *transaction)
        .await
        .unwrap();
    sleep(secs(5)).await;
    transaction.rollback().await.unwrap();
    let start = Instant::now();
    wait_until("renewed", async || {
        let now = "SELECT locked_until FROM jobs WHERE kind = 'endless'";
        let now: chrono::DateTime<chrono::Utc> =
            sqlx::query_scalar(now).fetch_one(&db.pool).await.unwrap();
        now > before
    })
    .await;
    assert!(start.elapsed() < millis(2500), "{:?}", start.elapsed());
    worker.stop().await;
}

/// Postgres has committed the claim, but its answer comes after the stop.
#[tokio::test]
async fn a_shutdown_waits_for_the_claim_it_has_sent() {
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let polite = handler("polite", async |_, stop: CancellationToken| {
        stop.cancelled().await;
        Err(JobError::Retry("stopping".into()))
    });
    let worker = start(&proxy.pool(&db), vec![polite], config());
    db.wait_for("jobs.clean_up", JobState::Done).await;
    proxy.stall_at(b"COMMIT");
    db.enqueue(job("polite")).await;
    db.wait_for("polite", JobState::Running).await;
    assert!(proxy.stalled());
    let answer = async {
        sleep(millis(200)).await;
        proxy.resume();
    };
    tokio::join!(worker.stop(), answer);
    let row = db.row("polite").await;
    assert_eq!(
        (row.state, row.max_attempts),
        (JobState::Ready, 11),
        "or it waits a minute"
    );
}

/// Otherwise the attempts are used up without a single run.
#[tokio::test]
async fn a_claim_that_takes_too_long_is_undone() {
    let db = Db::new().await;
    db.sql(
        "CREATE FUNCTION slow() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN PERFORM pg_sleep(1.5); RETURN NEW; END $$;
         CREATE TRIGGER slow BEFORE UPDATE ON jobs FOR EACH ROW
             WHEN (OLD.state = 'ready' AND NEW.state = 'running' AND NEW.kind = 'a')
             EXECUTE FUNCTION slow()",
    )
    .await;
    db.enqueue(NewJob {
        max_attempts: 1,
        ..job("a")
    })
    .await;
    let worker = start(
        &db.pool,
        vec![handler("a", async |_, _| Ok(()))],
        short_lease(),
    );
    sleep(secs(5)).await;
    let row = db.row("a").await;
    assert_eq!((row.state, row.attempt), (JobState::Ready, 0));
    db.sql("DROP TRIGGER slow ON jobs").await;
    db.wait_for("a", JobState::Done).await;
    worker.stop().await;
}

/// Postgres has run the claim, but its answer is lost with the connection.
#[tokio::test]
async fn a_claim_without_an_answer_uses_no_attempt() {
    /// The lease of `short_lease` as it is sent, which finds the claim.
    static LEASE: [u8; 8] = 3_000_000_i64.to_be_bytes();
    let db = Db::new().await;
    let proxy = Proxy::new().await;
    let ok = handler("a", async |_, _| Ok(()));
    let worker = start(&proxy.pool(&db), vec![ok], short_lease());
    db.wait_for("jobs.clean_up", JobState::Done).await;
    proxy.stall_at(&LEASE);
    db.enqueue(NewJob {
        max_attempts: 1,
        ..job("a")
    })
    .await;
    wait_until("the claim is sent", async || proxy.stalled()).await;
    let row = db.wait_for("a", JobState::Done).await;
    assert_eq!(row.attempt, 1);
    worker.stop().await;
}

/// Failed jobs wait for the transaction, more of them than there are connections.
/// The others keep their leases, and new ones start.
#[tokio::test]
async fn an_open_transaction_with_a_key_does_not_hold_up_other_jobs() {
    let db = Db::new().await;
    let fail = Arc::new(Semaphore::new(0));
    let stopped = Arc::new(AtomicUsize::new(0));
    let keyed = {
        let fail = fail.clone();
        limited("keyed", 5, move |_, _| {
            let fail = fail.clone();
            async move {
                fail.acquire().await.unwrap().forget();
                Err(JobError::Retry("down".into()))
            }
        })
    };
    let long = {
        let stopped = stopped.clone();
        handler("long", move |_, stop: CancellationToken| {
            let stopped = stopped.clone();
            async move {
                stop.cancelled().await;
                stopped.fetch_add(1, Ordering::SeqCst);
                Err(JobError::Retry("stopping".into()))
            }
        })
    };
    let other = handler("other", async |_, _| Ok(()));
    let config = WorkerConfig {
        lease: secs(6),
        ..config()
    };
    let worker = start(&db.pool, vec![keyed, long, other], config);
    let keys = || {
        (0..5).map(|n| NewJob {
            unique_key: Some(n.to_string()),
            ..job("keyed")
        })
    };
    for new in keys().chain([job("long")]) {
        db.enqueue(new).await;
    }
    wait_until("all run", async || {
        db.rows()
            .await
            .iter()
            .filter(|row| row.lease.is_some())
            .count()
            == 6
    })
    .await;
    let mut transaction = db.pool.begin().await.unwrap();
    let queue = PgQueue(db.pool.clone());
    for new in keys() {
        queue.enqueue_in(&mut transaction, new).await.unwrap();
    }
    fail.add_permits(5);
    // Longer than a lease, so that the failed ones also have to be recovered.
    for _ in 0..8 {
        sleep(secs(1)).await;
        let start = Instant::now();
        db.enqueue(job("other")).await;
        db.wait_for("other", JobState::Done).await;
        // Recovery can be waiting for a key.
        assert!(start.elapsed() < secs(4), "{:?}", start.elapsed());
        db.sql("DELETE FROM jobs WHERE kind = 'other'").await;
    }
    assert_eq!(stopped.load(Ordering::SeqCst), 0);
    assert_eq!(db.row("long").await.state, JobState::Running);
    transaction.commit().await.unwrap();
    wait_until("the new ones run", async || {
        let rows = db.rows().await;
        let running = |row: &&Row| row.kind == "keyed" && row.state == JobState::Running;
        rows.iter().filter(running).count() == 5
    })
    .await;
    fail.add_permits(5);
    worker.stop().await;
}
