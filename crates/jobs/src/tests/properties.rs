//! Random sequences of all state changes, compared with a simple model.

use std::collections::HashSet;

use app_core::error::ApiError;
use app_core::jobs::NewJob;
use proptest::prelude::*;
use proptest::sample::Index;
use proptest::test_runner::{Config, TestRunner};

use super::support::*;
use crate::store::{self, JobState, Outcome};

#[derive(Debug, Clone)]
enum Step {
    Enqueue {
        key: Option<u8>,
        max_attempts: u32,
    },
    Claim(usize),
    /// Of any claim ever made, so mostly of old ones.
    Settle(Index, Outcome),
    Renew(Index),
    Recover,
    Advance(u64),
    Cancel(Index),
    Retry(Index),
}

fn step() -> impl Strategy<Value = Step> {
    let outcome = prop_oneof![
        Just(Outcome::Done),
        Just(Outcome::Retry("retry".into())),
        Just(Outcome::Fatal("fatal".into())),
        Just(Outcome::Release),
    ];
    prop_oneof![
        3 => (prop::option::of(0..2u8), 1..4u32)
            .prop_map(|(key, max_attempts)| Step::Enqueue { key, max_attempts }),
        4 => (1..3usize).prop_map(Step::Claim),
        4 => (any::<Index>(), outcome).prop_map(|(index, outcome)| Step::Settle(index, outcome)),
        1 => any::<Index>().prop_map(Step::Renew),
        2 => Just(Step::Recover),
        3 => prop_oneof![1..15u64, 50..70u64].prop_map(Step::Advance),
        1 => any::<Index>().prop_map(Step::Cancel),
        2 => any::<Index>().prop_map(Step::Retry),
    ]
}

#[derive(Debug, Clone, PartialEq)]
struct Job {
    id: i64,
    key: Option<u8>,
    state: JobState,
    attempt: i32,
    max_attempts: i32,
    /// Seconds since the start.
    run_at: f64,
    locked_until: Option<f64>,
    cancelled: bool,
}

/// Whether another job in this state has the same key.
fn taken(model: &[Job], job: &Job, state: JobState) -> bool {
    let mut same = model
        .iter()
        .filter(|other| other.key.is_some() && other.key == job.key);
    same.any(|other| other.id != job.id && other.state == state)
}

impl Job {
    fn unfinished(&self) -> bool {
        matches!(self.state, JobState::Ready | JobState::Running)
    }

    fn end(&mut self, state: JobState) {
        self.state = state;
        self.locked_until = None;
    }

    /// The caller takes the exact time from the table, since it is random.
    fn fail_attempt(&mut self, another_waits: bool) {
        self.end(match another_waits {
            _ if self.cancelled || self.attempt >= self.max_attempts => JobState::Failed,
            true => JobState::Failed,
            false => JobState::Ready,
        });
        if self.state == JobState::Ready {
            self.run_at = f64::NAN;
        }
    }
}

const LEASE_SECONDS: f64 = LEASE.as_secs() as f64;

async fn check(db: &Db, steps: Vec<Step>) {
    db.sql("TRUNCATE jobs; UPDATE clock SET moved = '0', frozen = '2026-01-01T00:00:00Z'")
        .await;
    let mut now = 0.0;
    let mut model: Vec<Job> = vec![];
    let mut claims: Vec<(i64, i32)> = vec![];
    for step in steps {
        let description = format!("{step:?}");
        match step {
            Step::Enqueue { key, max_attempts } => {
                let unique_key = key.map(|key| key.to_string());
                db.enqueue(NewJob {
                    unique_key,
                    max_attempts,
                    ..job("a")
                })
                .await;
                let waits = |job: &Job| job.state == JobState::Ready && job.key == key;
                if let Some(job) = model.iter_mut().find(|job| key.is_some() && waits(job)) {
                    job.run_at = job.run_at.min(now);
                    job.max_attempts = job.max_attempts.max(job.attempt + max_attempts as i32);
                } else {
                    let id = db.rows().await.last().unwrap().id;
                    assert!(model.iter().all(|job| job.id < id));
                    model.push(Job {
                        id,
                        key,
                        state: JobState::Ready,
                        attempt: 0,
                        max_attempts: max_attempts as i32,
                        run_at: now,
                        locked_until: None,
                        cancelled: false,
                    });
                }
            }
            Step::Claim(limit) => {
                let before = model.clone();
                let mut due: Vec<_> = model
                    .iter_mut()
                    .filter(|job| job.state == JobState::Ready && job.run_at <= now)
                    .filter(|job| !taken(&before, job, JobState::Running))
                    .collect();
                due.sort_by(|a, b| (a.run_at, a.id).partial_cmp(&(b.run_at, b.id)).unwrap());
                let mut expected = vec![];
                for job in due.into_iter().take(limit) {
                    job.state = JobState::Running;
                    job.attempt += 1;
                    job.locked_until = Some(now + LEASE_SECONDS);
                    expected.push((job.id, job.attempt));
                }
                let claimed = db.claim("a", limit).await;
                let mut claimed: Vec<_> = claimed.iter().map(|c| (c.id, c.attempt)).collect();
                claimed.sort_unstable();
                expected.sort_unstable();
                assert_eq!(claimed, expected);
                claims.extend(claimed);
                assert_eq!(claims.iter().collect::<HashSet<_>>().len(), claims.len());
            }
            Step::Settle(index, outcome) if !claims.is_empty() => {
                let claim = *index.get(&claims);
                let before = model.clone();
                let held = model
                    .iter_mut()
                    .find(|job| (job.id, job.attempt) == claim && job.state == JobState::Running);
                let expected = held.map(|job| {
                    let another_waits = taken(&before, job, JobState::Ready);
                    match outcome {
                        Outcome::Done => job.end(JobState::Done),
                        Outcome::Fatal(_) => job.end(JobState::Failed),
                        Outcome::Retry(_) => job.fail_attempt(another_waits),
                        Outcome::Release => {
                            job.max_attempts += 1;
                            job.fail_attempt(another_waits);
                            if job.state == JobState::Ready {
                                job.run_at = now;
                            }
                        }
                    }
                    job.state
                });
                let state = store::settle(&db.pool, claim, &outcome, BACKOFF)
                    .await
                    .unwrap();
                assert_eq!(state, expected);
            }
            Step::Renew(index) if !claims.is_empty() => {
                let claim = *index.get(&claims);
                let held = model.iter_mut().find(|job| {
                    let running = job.state == JobState::Running && !job.cancelled;
                    (job.id, job.attempt) == claim && running
                });
                let valid = held.map(|job| job.locked_until = Some(now + LEASE_SECONDS));
                let renewed = store::renew(&db.pool, &[claim], LEASE).await.unwrap();
                assert_eq!(renewed.len(), usize::from(valid.is_some()));
            }
            Step::Recover => {
                let before = model.clone();
                for job in &mut model {
                    if job.locked_until.is_some_and(|until| until <= now) {
                        job.fail_attempt(taken(&before, job, JobState::Ready));
                    }
                }
                store::recover(&db.pool, BACKOFF, LEASE, secs(5))
                    .await
                    .unwrap();
            }
            Step::Advance(seconds) => {
                now += seconds as f64;
                db.advance(secs(seconds)).await;
            }
            Step::Cancel(index) if !model.is_empty() => {
                let index = index.index(model.len());
                let job = &mut model[index];
                let result = store::cancel(&db.pool, job.id).await;
                assert_eq!(result.is_ok(), job.unfinished());
                if job.unfinished() {
                    job.cancelled = true;
                }
                if job.state == JobState::Ready {
                    job.end(JobState::Failed);
                }
            }
            Step::Retry(index) if !model.is_empty() => {
                let index = index.index(model.len());
                let job = model[index].clone();
                let result = store::retry(&db.pool, job.id).await;
                let allowed = match job.state {
                    JobState::Ready => true,
                    JobState::Failed => !taken(&model, &job, JobState::Ready),
                    JobState::Running | JobState::Done => false,
                };
                assert_eq!(result.is_ok(), allowed);
                assert!(matches!(result, Ok(()) | Err(ApiError::Conflict(_))));
                if allowed {
                    let changed = &mut model[index];
                    changed.run_at = now;
                    changed.cancelled = false;
                    if job.state == JobState::Failed {
                        changed.max_attempts = job.attempt + 10;
                    }
                    changed.state = JobState::Ready;
                }
            }
            _ => {}
        }
        let rows = db.rows().await;
        assert_eq!(rows.len(), model.len());
        for (row, job) in rows.into_iter().zip(&mut model) {
            let run_at = now + row.due_in;
            if job.run_at.is_nan() {
                let full = 10.0 * 2f64.powi(job.attempt - 1);
                assert!((full / 2.0 - 1e-3..=full.min(3600.0) + 1e-3).contains(&row.due_in));
                job.run_at = run_at;
            }
            assert!(
                (job.run_at - run_at).abs() < 1e-3,
                "{description}: {job:?} {row:?}"
            );
            let actual = (row.id, row.state, row.attempt, row.max_attempts);
            let expected = (job.id, job.state, job.attempt, job.max_attempts);
            assert_eq!(actual, expected, "{description}");
            let locked_until = row.lease.map(|lease| (now + lease).round());
            assert_eq!(locked_until, job.locked_until, "{description}");
        }
        for job in model.iter().filter(|job| job.unfinished()) {
            assert!(
                !taken(&model, job, job.state),
                "one per key and state: {description}"
            );
        }
    }
}

#[test]
fn the_table_follows_the_model() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let db = runtime.block_on(Db::new());
    let config = Config {
        cases: 150,
        failure_persistence: None,
        ..Config::default()
    };
    let steps = prop::collection::vec(step(), 1..60);
    TestRunner::new(config)
        .run(&steps, |steps| {
            runtime.block_on(check(&db, steps));
            Ok(())
        })
        .unwrap();
}
