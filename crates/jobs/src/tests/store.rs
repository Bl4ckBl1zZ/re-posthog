use std::collections::HashSet;

use app_core::error::ApiError;
use app_core::jobs::{JobQueue as _, NewJob};
use serde_json::json;

use super::support::*;
use crate::PgQueue;
use crate::store::{self, JobState, Outcome, Room};

async fn settle(db: &Db, claim: (i64, i32), outcome: Outcome) -> Option<JobState> {
    store::settle(&db.pool, claim, &outcome, BACKOFF)
        .await
        .unwrap()
}

fn queue(db: &Db) -> PgQueue {
    PgQueue(db.pool.clone())
}

fn unique(key: &str) -> NewJob {
    NewJob {
        unique_key: Some(key.into()),
        ..job("a")
    }
}

fn retry() -> Outcome {
    Outcome::Retry("try again".into())
}

#[tokio::test]
async fn a_job_exists_only_if_its_transaction_commits() {
    let db = Db::new().await;
    let mut transaction = db.pool.begin().await.unwrap();
    queue(&db)
        .enqueue_in(&mut transaction, job("a"))
        .await
        .unwrap();
    assert!(db.claim("a", 1).await.is_empty());
    transaction.rollback().await.unwrap();
    assert!(db.rows().await.is_empty());

    let mut transaction = db.pool.begin().await.unwrap();
    let new = NewJob::new("a", json!({"n": 1}));
    queue(&db).enqueue_in(&mut transaction, new).await.unwrap();
    transaction.commit().await.unwrap();
    let claims = db.claim("a", 1).await;
    assert_eq!(
        (claims[0].attempt, &claims[0].payload),
        (1, &json!({"n": 1}))
    );
    assert_eq!(claims[0].kind, "a");
}

#[tokio::test]
async fn zero_attempts_are_refused() {
    let db = Db::new().await;
    let new = NewJob {
        max_attempts: 0,
        ..job("a")
    };
    let result = queue(&db).enqueue(new).await;
    assert!(matches!(result, Err(ApiError::Invalid { .. })));
}

async fn states(db: &Db) -> Vec<JobState> {
    db.rows().await.into_iter().map(|row| row.state).collect()
}

#[tokio::test]
async fn one_job_per_key_waits_and_one_runs() {
    use JobState::{Done, Ready, Running};
    let db = Db::new().await;
    let other_kind = NewJob {
        unique_key: Some("k".into()),
        ..job("b")
    };
    for new in [unique("k"), unique("k"), unique("other"), other_kind] {
        db.enqueue(new).await;
    }
    assert_eq!(db.rows().await.len(), 3);
    db.sql("DELETE FROM jobs WHERE kind = 'b' OR unique_key = 'other'")
        .await;

    let first = db.claim("a", 9).await[0].id;
    // A change during the run needs another run, but one is enough.
    db.enqueue(unique("k")).await;
    db.enqueue(unique("k")).await;
    assert_eq!(states(&db).await, [Running, Ready]);
    assert!(db.claim("a", 9).await.is_empty(), "never together");
    let next = store::next(&db.pool, &["a"], &[], LEASE).await.unwrap();
    assert_eq!(next.ready, None, "a worker need not look again");
    assert_eq!(settle(&db, (first, 1), Outcome::Done).await, Some(Done));
    assert_eq!(db.claim("a", 9).await.len(), 1);
    assert_eq!(states(&db).await, [Done, Running]);
}

#[tokio::test]
async fn a_failed_attempt_leaves_the_work_to_the_waiting_job() {
    use JobState::{Done, Failed, Ready};
    for (outcome, state) in [
        (retry(), Failed),
        (Outcome::Release, Failed),
        (Outcome::Done, Done),
        (Outcome::Fatal("no".into()), Failed),
    ] {
        let db = Db::new().await;
        db.enqueue(unique("k")).await;
        let first = db.claim("a", 1).await[0].id;
        db.enqueue(unique("k")).await;
        assert_eq!(settle(&db, (first, 1), outcome).await, Some(state));
        assert_eq!(states(&db).await, [state, Ready]);
        assert_eq!(db.rows().await[0].last_error.is_some(), state == Failed);
        assert_eq!(db.claim("a", 9).await.len(), 1);
    }
    // The same when the worker died, together with a job without a key.
    let db = Db::new().await;
    db.enqueue(unique("k")).await;
    db.enqueue(job("a")).await;
    assert_eq!(db.claim("a", 9).await.len(), 2);
    db.enqueue(unique("k")).await;
    db.advance(secs(61)).await;
    assert_eq!(
        store::recover(&db.pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap(),
        2
    );
    assert_eq!(states(&db).await, [Failed, Ready, Ready]);
}

/// The new job is not committed yet when the attempt ends.
#[tokio::test]
async fn a_job_added_while_an_attempt_ends() {
    use JobState::{Failed, Ready};
    for (recover, commit) in [(false, true), (false, false), (true, true), (true, false)] {
        let db = Db::new().await;
        db.enqueue(unique("k")).await;
        let first = db.claim("a", 1).await[0].id;
        db.advance(secs(61)).await;
        let mut transaction = db.pool.begin().await.unwrap();
        queue(&db)
            .enqueue_in(&mut transaction, unique("k"))
            .await
            .unwrap();
        let end = async {
            if recover {
                store::recover(&db.pool, BACKOFF, LEASE, secs(5))
                    .await
                    .unwrap();
            } else {
                let state = settle(&db, (first, 1), retry()).await;
                assert_eq!(state, Some(if commit { Failed } else { Ready }));
            }
        };
        let other = async {
            tokio::time::sleep(millis(200)).await;
            if commit {
                transaction.commit().await.unwrap();
            } else {
                transaction.rollback().await.unwrap();
            }
        };
        tokio::join!(end, other);
        let expected: &[JobState] = if commit { &[Failed, Ready] } else { &[Ready] };
        assert_eq!(states(&db).await, expected);
    }
}

#[tokio::test]
async fn adding_a_waiting_job_again_locks_it_until_the_commit() {
    let db = Db::new().await;
    for commit in [true, false] {
        db.sql("DELETE FROM jobs").await;
        db.enqueue(unique("k")).await;
        let mut transaction = db.pool.begin().await.unwrap();
        queue(&db)
            .enqueue_in(&mut transaction, unique("k"))
            .await
            .unwrap();
        assert!(
            db.claim("a", 1).await.is_empty(),
            "the new data cannot be seen yet"
        );
        if commit {
            transaction.commit().await.unwrap();
        } else {
            transaction.rollback().await.unwrap();
        }
        assert_eq!(db.claim("a", 1).await.len(), 1);
    }
}

/// The other order: the worker was first, so the change needs another run.
#[tokio::test]
async fn adding_a_job_again_while_a_worker_takes_it() {
    let db = Db::new().await;
    db.enqueue(unique("k")).await;
    let mut claim = db.pool.begin().await.unwrap();
    sqlx::query("UPDATE jobs SET state = 'running', attempt = 1, locked_until = now()")
        .execute(&mut *claim)
        .await
        .unwrap();
    let commit = async {
        tokio::time::sleep(millis(200)).await;
        claim.commit().await.unwrap();
    };
    tokio::join!(db.enqueue(unique("k")), commit);
    assert_eq!(states(&db).await, [JobState::Running, JobState::Ready]);
}

#[tokio::test]
async fn adding_a_waiting_job_again_can_only_make_it_earlier() {
    let db = Db::new().await;
    db.freeze().await;
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    for (delay, expected) in [(60, 60.0), (90, 60.0), (30, 30.0)] {
        let run_at = Some(now + secs(delay));
        db.enqueue(NewJob {
            run_at,
            ..unique("k")
        })
        .await;
        assert_eq!(db.row("a").await.due_in, expected);
    }
}

/// VOLATILE keeps Postgres from calling the slow clock while it plans the query.
///
/// The claim begins, sees job 1 waiting, and is then slow. Meanwhile job 1 runs,
/// fails and is retried by hand, while job 2 with its key is running.
#[tokio::test]
async fn a_claim_that_looked_too_early() {
    let db = Db::new().await;
    db.freeze().await;
    db.sql(
        "CREATE OR REPLACE FUNCTION now() RETURNS timestamptz LANGUAGE plpgsql VOLATILE AS $$
            BEGIN
                IF current_setting('application_name') = 'slow' THEN PERFORM pg_sleep(1); END IF;
                RETURN (SELECT frozen + moved FROM clock);
            END $$",
    )
    .await;
    db.enqueue(unique("k")).await;
    let first = db.row("a").await.id;
    let slow = options(&db.schema).application_name("slow");
    let slow = sqlx::PgPool::connect_with(slow).await.unwrap();
    let late = async {
        let room = Room {
            kind: "a",
            free: 1,
            running: 0,
        };
        store::claim(&slow, &[room], 1, LEASE).await.unwrap()
    };
    let meanwhile = async {
        tokio::time::sleep(millis(300)).await;
        assert_eq!(db.claim("a", 1).await[0].id, first);
        settle(&db, (first, 1), Outcome::Fatal("no".into())).await;
        db.enqueue(unique("k")).await;
        assert_ne!(db.claim("a", 1).await[0].id, first);
        store::retry(&db.pool, first).await.unwrap();
    };
    let (claims, ()) = tokio::join!(late, meanwhile);
    assert!(claims.is_empty(), "both would run");
    assert_eq!(states(&db).await, [JobState::Ready, JobState::Running]);
}

#[tokio::test]
async fn concurrent_claims_and_triggers_of_one_key() {
    let db = Db::new().await;
    let running = std::sync::atomic::AtomicUsize::new(0);
    let runs = std::sync::atomic::AtomicUsize::new(0);
    let worker = async |n: usize| {
        use std::sync::atomic::Ordering::SeqCst;
        // However often a worker comes too late: until there were enough runs.
        for round in 0.. {
            if runs.load(SeqCst) >= 100 {
                break;
            }
            db.enqueue(unique("k")).await;
            for claim in db.claim("a", 3).await {
                assert_eq!(running.fetch_add(1, SeqCst), 0);
                tokio::task::yield_now().await;
                running.fetch_sub(1, SeqCst);
                runs.fetch_add(1, SeqCst);
                let outcomes = [Outcome::Done, Outcome::Release, Outcome::Fatal("no".into())];
                let outcome = outcomes[(n + round) % 3].clone();
                let failed = outcome == Outcome::Fatal("no".into());
                assert!(
                    settle(&db, (claim.id, claim.attempt), outcome)
                        .await
                        .is_some()
                );
                if failed {
                    // Gives an old job back its place, or not if it is taken.
                    let _ = store::retry(&db.pool, claim.id).await;
                }
            }
        }
    };
    let all = futures::future::join_all((0..8).map(worker));
    tokio::time::timeout(secs(60), all).await.unwrap();
}

#[tokio::test]
async fn one_of_many_concurrent_jobs_with_a_key_is_added() {
    let db = Db::new().await;
    for round in 0..20 {
        let key = round.to_string();
        let adds = (0..10).map(|_| db.enqueue(unique(&key)));
        futures::future::join_all(adds).await;
        assert_eq!(db.rows().await.len(), round + 1);
    }
}

#[tokio::test]
async fn a_key_waits_for_the_transaction_that_has_it() {
    for commit in [true, false] {
        let db = Db::new().await;
        let mut transaction = db.pool.begin().await.unwrap();
        queue(&db)
            .enqueue_in(&mut transaction, unique("k"))
            .await
            .unwrap();
        let queue = queue(&db);
        let mut second = tokio::spawn(async move { queue.enqueue(unique("k")).await });
        assert!(
            tokio::time::timeout(millis(100), &mut second)
                .await
                .is_err()
        );
        if commit {
            transaction.commit().await.unwrap();
        } else {
            transaction.rollback().await.unwrap();
        }
        second.await.unwrap().unwrap();
        assert_eq!(db.rows().await.len(), 1);
    }
}

#[tokio::test]
async fn jobs_wait_for_their_time_and_run_in_its_order() {
    let db = Db::new().await;
    db.freeze().await;
    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    for (n, delay) in [(1, 20), (2, 10), (3, 30)] {
        let run_at = Some(now + secs(delay));
        db.enqueue(NewJob {
            run_at,
            ..NewJob::new("a", json!(n))
        })
        .await;
    }
    assert!(db.claim("a", 9).await.is_empty());
    let next = store::next(&db.pool, &["a"], &[], LEASE).await.unwrap();
    assert_eq!(next.ready, Some(10.0));
    db.advance(secs(20)).await;
    let first = db.claim("a", 1).await;
    let second = db.claim("a", 9).await;
    assert_eq!((&first[0].payload, first.len()), (&json!(2), 1));
    assert_eq!((&second[0].payload, second.len()), (&json!(1), 1));
}

#[tokio::test]
async fn claims_share_the_places_between_kinds() {
    let db = Db::new().await;
    for _ in 0..20 {
        db.enqueue(job("many")).await;
    }
    db.enqueue(job("few")).await;
    db.enqueue(job("unknown")).await;
    let room = |kind, free, running| Room {
        kind,
        free,
        running,
    };
    let claim = async |rooms: &[Room], limit| {
        let claims = store::claim(&db.pool, rooms, limit, LEASE).await.unwrap();
        let few = claims.iter().filter(|claim| claim.kind == "few").count();
        (claims.len(), few)
    };
    // Last in the queue, but the other kind already has a job running.
    assert_eq!(
        claim(&[room("many", 9, 1), room("few", 9, 0)], 1).await,
        (1, 1)
    );
    // The limit of the kind, then the limit of all.
    assert_eq!(
        claim(&[room("many", 3, 0), room("few", 9, 0)], 9).await,
        (3, 0)
    );
    assert_eq!(claim(&[room("many", 9, 0)], 4).await, (4, 0));
    assert_eq!(
        db.rows()
            .await
            .iter()
            .filter(|row| row.lease.is_some())
            .count(),
        8
    );
}

#[tokio::test]
async fn concurrent_claims_never_overlap() {
    let db = Db::new().await;
    db.sql("INSERT INTO jobs (kind) SELECT 'a' FROM generate_series(1, 500)")
        .await;
    let workers = (0..8).map(|_| async {
        let mut ids = vec![];
        loop {
            let claims = db.claim("a", 7).await;
            if claims.is_empty() {
                // Empty can also mean that the rest is locked right now.
                let left: i64 =
                    sqlx::query_scalar("SELECT count(*) FROM jobs WHERE state = 'ready'")
                        .fetch_one(&db.pool)
                        .await
                        .unwrap();
                if left == 0 {
                    break ids;
                }
            }
            ids.extend(claims.iter().map(|claim| claim.id));
        }
    });
    let ids: Vec<_> = futures::future::join_all(workers).await.concat();
    assert_eq!(ids.len(), 500);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 500);
    assert!(db.rows().await.iter().all(|row| row.attempt == 1));
}

#[tokio::test]
async fn delays_grow_up_to_the_limit() {
    let db = Db::new().await;
    db.freeze().await;
    db.enqueue(NewJob {
        max_attempts: 40,
        ..job("a")
    })
    .await;
    for attempt in 1..40 {
        let claims = db.claim("a", 1).await;
        assert_eq!(claims[0].attempt, attempt);
        let state = settle(&db, (claims[0].id, attempt), retry()).await;
        assert_eq!(state, Some(JobState::Ready));
        let delay = db.row("a").await.due_in;
        let full = (10.0 * 2f64.powi(attempt - 1)).min(3600.0);
        assert!(delay >= full / 2.0 && delay <= full, "{attempt}: {delay}");
        db.advance(secs(3600)).await;
    }
    let claims = db.claim("a", 1).await;
    let state = settle(&db, (claims[0].id, 40), retry()).await;
    assert_eq!(state, Some(JobState::Failed));
    assert_eq!(db.row("a").await.last_error.unwrap(), "try again");
}

#[tokio::test]
async fn delays_differ_between_jobs() {
    let db = Db::new().await;
    db.freeze().await;
    db.sql(
        "INSERT INTO jobs (kind, attempt, state, locked_until)
            SELECT 'a', 1, 'running', now() FROM generate_series(1, 50)",
    )
    .await;
    assert_eq!(
        store::recover(&db.pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap(),
        50
    );
    let rows = db.rows().await;
    let delays: HashSet<_> = rows.iter().map(|row| row.due_in.to_bits()).collect();
    assert!(delays.len() > 40);
}

#[tokio::test]
async fn a_scheduled_job_waits_at_most_one_interval() {
    let db = Db::new().await;
    db.freeze().await;
    store::register(&db.pool, &[("a", secs(60))]).await.unwrap();
    db.sql(
        "INSERT INTO jobs (kind, attempt, state, locked_until)
            VALUES ('a', 9, 'running', now() + '1 minute')",
    )
    .await;
    let id = db.row("a").await.id;
    settle(&db, (id, 9), retry()).await;
    assert!((30.0..=60.0).contains(&db.row("a").await.due_in));
}

#[tokio::test]
async fn only_the_holder_of_a_running_job_can_end_it() {
    let db = Db::new().await;
    db.freeze().await;
    db.sql(
        "INSERT INTO jobs (kind, attempt, state, finished_at, locked_until) VALUES
            ('ready', 1, 'ready', NULL, NULL), ('done', 1, 'done', now(), NULL),
            ('failed', 1, 'failed', now(), NULL), ('later', 2, 'running', NULL, now())",
    )
    .await;
    let before = db.rows().await;
    for row in &before {
        let claim = (row.id, 1);
        for outcome in [
            Outcome::Done,
            retry(),
            Outcome::Fatal("no".into()),
            Outcome::Release,
        ] {
            assert_eq!(settle(&db, claim, outcome).await, None);
        }
        assert!(
            store::renew(&db.pool, &[claim], LEASE)
                .await
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(db.rows().await, before);
}

#[tokio::test]
async fn every_end_of_an_attempt() {
    let db = Db::new().await;
    for (outcome, state, max_attempts) in [
        (Outcome::Done, JobState::Done, 10),
        (retry(), JobState::Ready, 10),
        (Outcome::Fatal("no\0 way".into()), JobState::Failed, 10),
        // Does not use up an attempt.
        (Outcome::Release, JobState::Ready, 11),
    ] {
        db.sql("DELETE FROM jobs").await;
        db.enqueue(job("a")).await;
        let claims = db.claim("a", 1).await;
        assert!(db.row("a").await.lease.unwrap() > 59.0);
        assert_eq!(
            settle(&db, (claims[0].id, 1), outcome.clone()).await,
            Some(state)
        );
        let row = db.row("a").await;
        assert_eq!(
            (row.state, row.attempt, row.max_attempts),
            (state, 1, max_attempts)
        );
        if let Outcome::Fatal(_) = outcome {
            assert_eq!(row.last_error.unwrap(), "no way");
        }
    }
}

#[tokio::test]
async fn a_long_error_is_cut() {
    let db = Db::new().await;
    db.enqueue(job("a")).await;
    let claims = db.claim("a", 1).await;
    settle(&db, (claims[0].id, 1), Outcome::Fatal("ü".repeat(9000))).await;
    assert_eq!(db.row("a").await.last_error.unwrap().chars().count(), 2000);
}

#[tokio::test]
async fn jobs_of_a_dead_worker_are_freed_after_the_lease() {
    let db = Db::new().await;
    db.enqueue(NewJob {
        max_attempts: 2,
        ..job("a")
    })
    .await;
    let first = db.claim("a", 1).await;
    db.advance(secs(50)).await;
    let key = (first[0].id, 1);
    assert_eq!(store::renew(&db.pool, &[key], LEASE).await.unwrap(), [key]);
    db.advance(secs(50)).await;
    assert_eq!(
        store::recover(&db.pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap(),
        0,
        "was renewed"
    );
    db.advance(secs(11)).await;
    assert_eq!(
        store::recover(&db.pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap(),
        1
    );
    assert_eq!(db.row("a").await.state, JobState::Ready);
    db.advance(secs(10)).await;
    assert_eq!(db.claim("a", 1).await[0].attempt, 2);
    assert_eq!(
        settle(&db, key, Outcome::Done).await,
        None,
        "the old holder is too late"
    );
    db.advance(secs(61)).await;
    store::recover(&db.pool, BACKOFF, LEASE, secs(5))
        .await
        .unwrap();
    let row = db.row("a").await;
    assert_eq!(
        row.state,
        JobState::Failed,
        "it may be what kills the workers"
    );
    assert!(row.last_error.is_some());
}

#[tokio::test]
async fn a_schedule_runs_once_per_interval() {
    let db = Db::new().await;
    db.freeze().await;
    let schedules = [("a", secs(60)), ("b", secs(3600))];
    for _ in 0..3 {
        store::register(&db.pool, &schedules).await.unwrap();
    }
    // Several workers at the same moment, as many as there are connections.
    let trigger = async || {
        let all = (0..8).map(|_| store::trigger(&db.pool, &["a", "b"], secs(5)));
        let added = futures::future::join_all(all).await;
        added.into_iter().map(Result::unwrap).sum::<usize>()
    };
    let finish = async || {
        for claim in db.claim("a", 9).await {
            settle(&db, (claim.id, claim.attempt), Outcome::Done).await;
        }
    };
    assert_eq!(trigger().await, 2, "new schedules are due at once");
    finish().await;
    for _ in 0..5 {
        assert_eq!(trigger().await, 0);
        db.advance(secs(59)).await;
        assert_eq!(trigger().await, 0);
        db.advance(secs(1)).await;
        assert_eq!(trigger().await, 1);
        finish().await;
    }
    // A long downtime gives one run, and the next one is on the grid again.
    db.advance(secs(60 * 20 + 45)).await;
    assert_eq!(trigger().await, 1);
    finish().await;
    let next = store::next(&db.pool, &[], &["a"], LEASE).await.unwrap();
    assert_eq!(next.schedule, Some(15.0));
    // While one runs, a single other one can wait.
    db.advance(secs(15)).await;
    assert_eq!(trigger().await, 1);
    assert_eq!(db.claim("a", 9).await.len(), 1);
    for _ in 0..3 {
        db.advance(secs(60)).await;
        trigger().await;
        let rows = db.rows().await;
        let waiting = rows
            .iter()
            .filter(|row| row.kind == "a" && row.state == JobState::Ready);
        assert_eq!(waiting.count(), 1);
    }
}

#[tokio::test]
async fn a_shorter_interval_applies_at_once() {
    let db = Db::new().await;
    db.freeze().await;
    let next = async || {
        store::next(&db.pool, &[], &["a"], LEASE)
            .await
            .unwrap()
            .schedule
    };
    store::register(&db.pool, &[("a", secs(86400))])
        .await
        .unwrap();
    store::trigger(&db.pool, &["a"], secs(5)).await.unwrap();
    assert_eq!(next().await, Some(86400.0));
    store::register(&db.pool, &[("a", secs(60))]).await.unwrap();
    assert_eq!(next().await, Some(60.0));
    store::register(&db.pool, &[("a", secs(600))])
        .await
        .unwrap();
    assert_eq!(next().await, Some(60.0), "a longer one after the next run");
    // A worker without this kind leaves it alone.
    db.advance(secs(60)).await;
    assert_eq!(store::trigger(&db.pool, &["b"], secs(5)).await.unwrap(), 0);
}

#[tokio::test]
async fn old_finished_jobs_are_deleted() {
    let db = Db::new().await;
    db.sql(
        "INSERT INTO jobs (kind, state, finished_at)
            SELECT 'old', 'done', now() - '8 days'::interval FROM generate_series(1, 1500);
            INSERT INTO jobs (kind, state, finished_at, run_at) VALUES
            ('new', 'done', now(), now()), ('failed', 'failed', now() - '8 days'::interval, now()),
            ('ready', 'ready', NULL, now() - '90 days'::interval)",
    )
    .await;
    let clean = async |state, days: u64| {
        store::clean_up(&db.pool, state, secs(days * 86400))
            .await
            .unwrap()
    };
    assert!(clean(JobState::Done, 7).await, "there is more");
    assert!(!clean(JobState::Done, 7).await);
    assert!(!clean(JobState::Failed, 30).await);
    let kinds: Vec<_> = db.rows().await.into_iter().map(|row| row.kind).collect();
    assert_eq!(kinds, ["new", "failed", "ready"]);
}

#[tokio::test]
async fn retry_by_hand() {
    let db = Db::new().await;
    db.freeze().await;
    db.enqueue(NewJob {
        max_attempts: 1,
        ..unique("k")
    })
    .await;
    let claims = db.claim("a", 1).await;
    let id = claims[0].id;
    let running = store::retry(&db.pool, id).await;
    assert!(matches!(running, Err(ApiError::Conflict(_))));
    settle(&db, (id, 1), retry()).await;
    store::retry(&db.pool, id).await.unwrap();
    // The attempt goes on counting: the first holder must stay locked out.
    let claims = db.claim("a", 1).await;
    assert_eq!((claims[0].attempt, db.row("a").await.max_attempts), (2, 11));
    // Now it waits for its next attempt; a retry ends the wait.
    settle(&db, (id, 2), retry()).await;
    assert!(db.claim("a", 1).await.is_empty());
    store::retry(&db.pool, id).await.unwrap();
    assert_eq!(db.claim("a", 1).await.len(), 1);
    settle(&db, (id, 3), Outcome::Fatal("Cancelled.".into())).await;
    assert_ne!(
        db.row("a").await.last_error.unwrap(),
        "Cancelled.",
        "nobody cancelled it"
    );
    db.enqueue(unique("k")).await;
    let taken = store::retry(&db.pool, id).await;
    assert!(matches!(taken, Err(ApiError::Conflict(_))));
    assert!(matches!(
        store::retry(&db.pool, -1).await,
        Err(ApiError::NotFound)
    ));
}

#[tokio::test]
async fn cancel_a_waiting_job() {
    let db = Db::new().await;
    db.enqueue(job("a")).await;
    let id = db.row("a").await.id;
    store::cancel(&db.pool, id).await.unwrap();
    let row = db.row("a").await;
    assert_eq!(
        (row.state, row.last_error.as_deref()),
        (JobState::Failed, Some("Cancelled."))
    );
    let again = store::cancel(&db.pool, id).await;
    assert!(matches!(again, Err(ApiError::Conflict(_))));
    let missing = store::cancel(&db.pool, -1).await;
    assert!(matches!(missing, Err(ApiError::NotFound)));
    store::retry(&db.pool, id).await.unwrap();
    // It is a normal job again.
    assert_eq!(db.claim("a", 1).await.len(), 1);
    assert_eq!(
        store::renew(&db.pool, &[(id, 1)], LEASE).await.unwrap(),
        [(id, 1)]
    );
    assert_eq!(settle(&db, (id, 1), retry()).await, Some(JobState::Ready));
}

/// It keeps its place and its key until its worker has stopped it.
#[tokio::test]
async fn cancel_a_running_job() {
    for (outcome, state, error) in [
        (Some(Outcome::Release), JobState::Failed, Some("Cancelled.")),
        (Some(retry()), JobState::Failed, Some("Cancelled.")),
        (Some(Outcome::Done), JobState::Done, None),
        // The worker is dead.
        (None, JobState::Failed, Some("Cancelled.")),
    ] {
        let db = Db::new().await;
        db.enqueue(unique("k")).await;
        let id = db.claim("a", 1).await[0].id;
        for _ in 0..2 {
            store::cancel(&db.pool, id).await.unwrap();
        }
        db.enqueue(unique("k")).await;
        assert!(
            store::renew(&db.pool, &[(id, 1)], LEASE)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            store::retry(&db.pool, id).await,
            Err(ApiError::Conflict(_))
        ));
        assert!(db.claim("a", 9).await.is_empty());
        if let Some(outcome) = outcome {
            assert_eq!(settle(&db, (id, 1), outcome).await, Some(state));
        } else {
            db.advance(secs(61)).await;
            assert_eq!(
                store::recover(&db.pool, BACKOFF, LEASE, secs(5))
                    .await
                    .unwrap(),
                1
            );
        }
        let row = db.rows().await.remove(0);
        assert_eq!((row.state, row.last_error.as_deref()), (state, error));
        assert_eq!(db.claim("a", 9).await.len(), 1);
    }
}

/// As `a_claim_that_looked_too_early`, with a cancel in place of a run.
#[tokio::test]
async fn a_claim_that_looked_before_a_cancel() {
    let db = Db::new().await;
    db.sql(
        "CREATE OR REPLACE FUNCTION now() RETURNS timestamptz LANGUAGE plpgsql VOLATILE AS $$
             BEGIN
                 IF current_setting('application_name') = 'slow' THEN PERFORM pg_sleep(1); END IF;
                 RETURN clock_timestamp();
             END $$",
    )
    .await;
    db.enqueue(unique("k")).await;
    let first = db.row("a").await.id;
    let slow = options(&db.schema).application_name("slow");
    let slow = sqlx::PgPool::connect_with(slow).await.unwrap();
    let late = async {
        let room = Room {
            kind: "a",
            free: 1,
            running: 0,
        };
        store::claim(&slow, &[room], 1, LEASE).await.unwrap()
    };
    let meanwhile = async {
        tokio::time::sleep(millis(300)).await;
        store::cancel(&db.pool, first).await.unwrap();
        db.enqueue(unique("k")).await;
        assert_eq!(db.claim("a", 1).await.len(), 1);
        store::retry(&db.pool, first).await.unwrap();
    };
    let (claims, ()) = tokio::join!(late, meanwhile);
    assert!(claims.is_empty(), "both would run");
}

#[tokio::test]
async fn each_trigger_has_all_its_attempts() {
    let db = Db::new().await;
    db.freeze().await;
    for attempt in 1..=12 {
        db.enqueue(unique("k")).await;
        let claim = db.claim("a", 1).await.remove(0);
        assert_eq!(claim.attempt, attempt);
        settle(&db, (claim.id, attempt), retry()).await;
    }
    let row = db.row("a").await;
    assert_eq!((row.state, row.max_attempts), (JobState::Ready, 21));
    // Neither less than before, nor more than fits.
    for (max_attempts, expected) in [(1, 21), (u32::MAX, i32::MAX), (10, i32::MAX)] {
        db.enqueue(NewJob {
            max_attempts,
            ..unique("k")
        })
        .await;
        assert_eq!(db.row("a").await.max_attempts, expected);
    }
}

#[tokio::test]
async fn work_left_to_a_job_that_is_due_tomorrow_is_not_postponed() {
    for (outcome, latest) in [(Outcome::Release, 0.0), (retry(), 10.0)] {
        let db = Db::new().await;
        db.freeze().await;
        db.enqueue(unique("k")).await;
        let first = db.claim("a", 1).await[0].id;
        db.sql(
            "INSERT INTO jobs (kind, unique_key, run_at) VALUES ('a', 'k', now() + '1 day'),
                ('a', 'other', now() + '1 day')",
        )
        .await;
        assert_eq!(
            settle(&db, (first, 1), outcome).await,
            Some(JobState::Failed)
        );
        let rows = db.rows().await;
        assert_eq!((rows[1].due_in, rows[2].due_in), (latest, 86400.0));
    }
}

/// A pool like that of the worker, which does not wait long for locks.
async fn impatient(db: &Db) -> sqlx::PgPool {
    let options = options(&db.schema).options([("lock_timeout", "200")]);
    sqlx::PgPool::connect_with(options).await.unwrap()
}

/// If recovery held both jobs, each side would wait for the other.
#[tokio::test]
async fn recovery_does_not_deadlock_with_a_transaction() {
    for (held, wanted) in [("1", "2"), ("2", "1")] {
        let db = Db::new().await;
        db.sql(
            "INSERT INTO jobs (kind, unique_key, state, attempt, locked_until)
                SELECT 'a', n::text, 'running', 1, now() FROM generate_series(1, 2) n",
        )
        .await;
        let mut transaction = db.pool.begin().await.unwrap();
        queue(&db)
            .enqueue_in(&mut transaction, unique(held))
            .await
            .unwrap();
        // Waits for locks as long as it takes.
        let recover = store::recover(&db.pool, BACKOFF, LEASE, secs(5));
        let other = async {
            tokio::time::sleep(millis(300)).await;
            queue(&db)
                .enqueue_in(&mut transaction, unique(wanted))
                .await
                .unwrap();
            transaction.commit().await.unwrap();
        };
        let (freed, ()) = tokio::join!(recover, other);
        assert!(freed.unwrap() >= 1);
    }
}

#[tokio::test]
async fn blocked_keys_do_not_keep_others_from_recovery() {
    let db = Db::new().await;
    // The blocked ones are the oldest.
    db.sql(
        "INSERT INTO jobs (kind, unique_key, state, attempt, locked_until)
            SELECT 'a', n::text, 'running', 1, now() + n * '1 ms'::interval - '1 s'::interval
            FROM generate_series(1, 40) n",
    )
    .await;
    let mut transaction = db.pool.begin().await.unwrap();
    for n in 1..=20 {
        queue(&db)
            .enqueue_in(&mut transaction, unique(&n.to_string()))
            .await
            .unwrap();
    }
    let pool = impatient(&db).await;
    let (mut freed, mut looks) = (0, 0);
    // Half of the free ones: the last few are hard to hit in random order.
    while freed < 10 {
        let start = std::time::Instant::now();
        freed += store::recover(&pool, BACKOFF, LEASE, millis(500))
            .await
            .unwrap();
        assert!(start.elapsed() < millis(1500), "{:?}", start.elapsed());
        looks += 1;
        assert!(looks < 40, "{freed}");
    }
    transaction.commit().await.unwrap();
    assert_eq!(
        store::recover(&pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap(),
        40 - freed
    );
}

/// The clock of the database was a year ahead for a while, and is right again while
/// the workers go on. One scheduled job waits for its next attempt.
#[tokio::test]
async fn schedules_recover_from_a_clock_error() {
    let db = Db::new().await;
    db.freeze().await;
    store::register(&db.pool, &[("a", secs(60))]).await.unwrap();
    db.advance(secs(365 * 86400)).await;
    let trigger = async || store::trigger(&db.pool, &["a"], secs(5)).await.unwrap();
    let next = async || {
        store::next(&db.pool, &[], &["a"], LEASE)
            .await
            .unwrap()
            .schedule
    };
    assert_eq!(trigger().await, 1);
    let claim = db.claim("a", 1).await.remove(0);
    settle(&db, (claim.id, 1), retry()).await;
    db.sql("UPDATE clock SET moved = '0'").await;
    assert_eq!(next().await, Some(0.0));
    assert_eq!(trigger().await, 0);
    assert_eq!(next().await, Some(60.0));
    db.advance(secs(60)).await;
    assert_eq!(trigger().await, 1);
    assert_eq!(db.claim("a", 1).await.len(), 1);
}

/// The worker died while the clock was a year ahead. It could also be alive, so its
/// lease is made short enough and not ended.
#[tokio::test]
async fn leases_recover_from_a_clock_error() {
    let db = Db::new().await;
    db.freeze().await;
    db.advance(secs(365 * 86400)).await;
    db.enqueue(job("a")).await;
    let id = db.claim("a", 1).await[0].id;
    db.sql("UPDATE clock SET moved = '0'").await;
    let expired = async || {
        store::next(&db.pool, &[], &[], LEASE)
            .await
            .unwrap()
            .expired
    };
    let recover = async || {
        store::recover(&db.pool, BACKOFF, LEASE, secs(5))
            .await
            .unwrap()
    };
    assert_eq!(expired().await, Some(0.0));
    assert_eq!(recover().await, 0);
    assert_eq!(expired().await, Some(600.0));
    let renewed = store::renew(&db.pool, &[(id, 1)], LEASE).await.unwrap();
    assert_eq!(renewed, [(id, 1)], "the worker can go on");
    db.advance(secs(601)).await;
    assert_eq!(recover().await, 1);
}

/// Someone holds the key of one schedule. The others still run, and it runs later.
#[tokio::test]
async fn a_held_key_does_not_stop_the_other_schedules() {
    let db = Db::new().await;
    db.freeze().await;
    let kinds = ["a", "b", "c", "d"];
    store::register(&db.pool, &kinds.map(|kind| (kind, secs(60))))
        .await
        .unwrap();
    let mut transaction = db.pool.begin().await.unwrap();
    queue(&db)
        .enqueue_in(&mut transaction, unique("schedule"))
        .await
        .unwrap();
    let pool = impatient(&db).await;
    let added = store::trigger(&pool, &kinds, secs(5)).await.unwrap();
    assert_eq!(added, 3);
    transaction.rollback().await.unwrap();
    assert_eq!(store::trigger(&pool, &kinds, secs(5)).await.unwrap(), 1);
    assert_eq!(db.rows().await.len(), 4);
}

/// Connections keep their plans, which are then made without the numbers.
#[tokio::test]
async fn a_claim_does_not_read_the_finished_jobs() {
    let db = Db::new().await;
    db.sql(
        "INSERT INTO jobs (kind, state, finished_at)
            SELECT 'a', 'done', now() FROM generate_series(1, 30000);
            INSERT INTO jobs (kind) SELECT 'a' FROM generate_series(1, 30000);
            ANALYZE jobs",
    )
    .await;
    let options = options(&db.schema).options([("plan_cache_mode", "force_generic_plan")]);
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let pool = one.connect_with(options).await.unwrap();
    let read = async || -> i64 {
        sqlx::query("SELECT pg_stat_force_next_flush()")
            .execute(&pool)
            .await
            .unwrap();
        let read = "SELECT seq_tup_read FROM pg_stat_user_tables WHERE relid = 'jobs'::regclass";
        sqlx::query_scalar(read).fetch_one(&pool).await.unwrap()
    };
    let before = read().await;
    let room = Room {
        kind: "a",
        free: 8,
        running: 0,
    };
    assert_eq!(
        store::claim(&pool, &[room], 8, LEASE).await.unwrap().len(),
        8
    );
    assert_eq!(read().await, before);
}
