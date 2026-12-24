//! What a review found, and the rules that no other test would miss.

use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::migration;
use app_core::persons::{
    GroupChange, ImportedPerson, MergeKind, MergeRefusal, PersonStore, Properties, person_uuid,
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::Connection;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::jobs::{close, erase_all, event, insert, names};
use super::outbox::rows;
use super::support::{EVENTS, Setup, at, change, merge, object, plain};
use crate::edit::{self, Also, Key, Selection, Split};
use crate::{erase, outbox};

fn ids(ids: &[&str]) -> Selection {
    Selection::DistinctIds(ids.iter().map(|id| (*id).into()).collect())
}

async fn delete(setup: &Setup, id: &str, delete_events: bool) {
    let access = setup.access(setup.team());
    let also = Also {
        events: delete_events,
        recordings: false,
    };
    let deleted = edit::delete(&setup.context, &access, ids(&[id]), also).await;
    assert_eq!(deleted.unwrap(), 1, "{id}");
}

async fn split_off(setup: &Setup, person: Uuid, id: &str) {
    let split = Split::These(vec![id.into()]);
    let access = setup.access(setup.team());
    edit::split(&setup.context, &access, Key::Uuid(person), split)
        .await
        .unwrap();
}

fn copy(uuid: Uuid, ids: &[&str], properties: Value) -> ImportedPerson {
    ImportedPerson {
        uuid,
        created_at: at(0),
        is_identified: false,
        version: 4,
        properties: object(properties),
        distinct_ids: ids.iter().map(|id| ((*id).into(), 0)).collect(),
    }
}

/// Another process, such as an import from the command line, holds the team.
async fn hold_team(setup: &Setup) -> sqlx::PgConnection {
    let mut other = connection(setup).await;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind((0x7065_7273 << 32) ^ setup.team().0)
        .execute(&mut other)
        .await
        .unwrap();
    other
}

/// Not from the pool.
async fn connection(setup: &Setup) -> sqlx::PgConnection {
    let options = setup.context.postgres.connect_options();
    sqlx::PgConnection::connect_with(&options).await.unwrap()
}

#[tokio::test]
async fn a_new_id_does_not_join_an_identified_person() {
    let setup = Setup::new().await;
    let team = setup.team();
    let mut alice = change("alice", 0, json!({"mail": "alice"}));
    alice.identify = true;
    setup.apply(vec![alice]).await;
    let results = setup
        .apply(vec![merge("bob", 5, "alice", MergeKind::Safe)])
        .await;
    assert_eq!(results[0].refused, Some(MergeRefusal::SourceIdentified));
    assert_eq!(results[0].person_id, person_uuid(team, "bob"));
    assert_eq!(
        setup.now("bob").await,
        Some((person_uuid(team, "bob"), json!({})))
    );
    assert_eq!(
        setup.now("alice").await.unwrap().1,
        json!({"mail": "alice"})
    );
    let results = setup
        .apply(vec![merge("eve", 6, "alice", MergeKind::Force)])
        .await;
    assert_eq!(results[0].person_id, person_uuid(team, "alice"));
    setup.finish().await;
}

/// `erase` has to wait while another job changes events.
#[tokio::test]
async fn one_job_changes_events_at_a_time() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let person = person_uuid(setup.team(), "p");
    setup.apply(vec![change("p", 0, json!({}))]).await;
    insert(&setup, vec![event(&setup, "gone", "p", person, Utc::now())]).await;
    delete(&setup, "p", true).await;
    let mut other = connection(&setup).await;
    let lock = sqlx::query("SELECT pg_advisory_lock($1)").bind(crate::events::LOCK);
    lock.execute(&mut other).await.unwrap();
    let release = async {
        sleep(Duration::from_millis(1_500)).await;
        assert_eq!(names(&setup).await, ["gone"], "the other job still runs");
        other.close().await.unwrap();
    };
    tokio::join!(erase_all(&setup), release);
    assert_eq!(names(&setup).await, [] as [&str; 0]);
    setup.finish().await;
}

/// With a fold at the same time, the events change their person while they are
/// looked for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_and_folding_at_once() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let uuid = |id: &str| person_uuid(setup.team(), id);
    let month = chrono::TimeDelta::days(31);
    for round in 0..3 {
        let (a, b) = (format!("a{round}"), format!("b{round}"));
        setup
            .apply(vec![change(&a, 0, json!({})), change(&b, 0, json!({}))])
            .await;
        let events = (0..6).map(|n| event(&setup, "gone", &b, uuid(&b), Utc::now() - month * n));
        insert(&setup, events.collect()).await;
        setup.apply(vec![merge(&a, 1, &b, MergeKind::Safe)]).await;
        // Folding needs its override, which the deletion replaces.
        outbox::flush(&setup.context.postgres, &setup.context.clickhouse)
            .await
            .unwrap();
        let stop = CancellationToken::new();
        let fold = crate::fold::fold(&setup.context, &stop);
        let erase = async {
            sleep(Duration::from_millis(40)).await;
            delete(&setup, &a, true).await;
            erase_all(&setup).await;
        };
        let (folded, ()) = tokio::join!(fold, erase);
        folded.map_err(|error| error.0).unwrap();
        assert_eq!(names(&setup).await, [] as [&str; 0], "round {round}");
    }
    setup.finish().await;
}

/// The job is done when a search finds nothing, not when it has deleted what the
/// first one found.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_searches_again() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let person = person_uuid(setup.team(), "p");
    setup.apply(vec![change("p", 0, json!({}))]).await;
    let month = chrono::TimeDelta::days(31);
    let old = |n: i32| event(&setup, "gone", "p", person, Utc::now() - month * n);
    insert(&setup, (1..13).map(old).collect()).await;
    let late: Vec<_> = (0..40).map(|_| old(2)).collect();
    delete(&setup, "p", true).await;
    let more = async {
        for event in late {
            insert(&setup, vec![event]).await;
            sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::join!(erase_all(&setup), more);
    let left = names(&setup).await.len();
    assert!(left <= 5, "{left}");
    setup.finish().await;
}

#[tokio::test]
async fn text_that_compresses_well_does_not_fill_the_memory() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let large = |n: usize| change(&n.to_string(), 0, json!({"x": "x".repeat(600_000)}));
    for part in [0..20, 20..40] {
        setup.apply(part.map(large).collect()).await;
    }
    let (pool, clickhouse) = (&setup.context.postgres, &setup.context.clickhouse);
    let (first, _) = outbox::insert(pool, clickhouse).await.unwrap();
    assert!((1..=16).contains(&first.len()), "{} of 600 KB", first.len());
    outbox::flush(pool, clickhouse).await.unwrap();
    let count = "SELECT count() AS n FROM persons FINAL WHERE team_id = {team:Int64}";
    assert_eq!(rows(&setup, count).await, [json!({"n": 40})]);
    setup.finish().await;
}

/// Only one round at a time reads the rows, or they would be sent twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_rounds_at_once() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let persons = (0..500).map(|n| change(&n.to_string(), 0, json!({})));
    setup.apply(persons.collect()).await;
    let send = || outbox::send(&setup.context.postgres, &setup.context.clickhouse);
    let sent = tokio::join!(send(), send(), send(), send());
    let sent = [sent.0, sent.1, sent.2, sent.3].map(Result::unwrap);
    let rows: usize = sent.iter().map(|(rows, _)| rows).sum();
    assert_eq!(rows, 500, "{sent:?}");
    setup.finish().await;
}

#[tokio::test]
async fn events_of_someone_who_was_split_off_stay() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let a = person_uuid(setup.team(), "a");
    let first = [
        change("a", 0, json!({})),
        merge("a", 1, "c", MergeKind::Force),
    ];
    setup.apply(first.into()).await;
    let yesterday = Utc::now() - chrono::TimeDelta::days(1);
    let events = [("gone", "a"), ("of c", "c")];
    let events = events.map(|(name, id)| event(&setup, name, id, a, yesterday));
    insert(&setup, events.into()).await;
    split_off(&setup, a, "c").await;
    // Its events were to stay, and only its override says that they are not of `a`.
    delete(&setup, "c", false).await;
    delete(&setup, "a", true).await;
    erase_all(&setup).await;
    assert_eq!(names(&setup).await, ["of c"]);
    setup.finish().await;
}

/// With both an event time before and an arrival after the request.
#[tokio::test]
async fn events_that_arrive_after_the_request_stay() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let person = person_uuid(setup.team(), "p");
    setup.apply(vec![change("p", 0, json!({}))]).await;
    let yesterday = Utc::now() - chrono::TimeDelta::days(1);
    insert(&setup, vec![event(&setup, "gone", "p", person, yesterday)]).await;
    delete(&setup, "p", true).await;
    sleep(Duration::from_millis(5)).await;
    insert(
        &setup,
        vec![event(&setup, "offline until now", "p", person, yesterday)],
    )
    .await;
    erase_all(&setup).await;
    assert_eq!(names(&setup).await, ["offline until now"]);
    setup.finish().await;
}

/// Someone else, whose events were to stay, was deleted after the request.
#[tokio::test]
async fn a_later_deletion_does_not_keep_events() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let uuid = |id: &str| person_uuid(setup.team(), id);
    setup
        .apply(["a", "b", "c"].map(|id| change(id, 0, json!({}))).into())
        .await;
    let yesterday = Utc::now() - chrono::TimeDelta::days(1);
    // Stored with `a`, of which `b` was a part once.
    let events = [("gone", "b", "a"), ("c", "c", "c")];
    let events = events.map(|(name, id, of)| event(&setup, name, id, uuid(of), yesterday));
    insert(&setup, events.into()).await;
    delete(&setup, "b", true).await;
    let first = std::mem::take(&mut *setup.jobs.0.lock().unwrap());
    delete(&setup, "a", false).await;
    delete(&setup, "c", true).await;
    let second = std::mem::replace(&mut *setup.jobs.0.lock().unwrap(), first);
    erase_all(&setup).await;
    assert_eq!(names(&setup).await, ["c"]);
    let waiting = "SELECT count(*) FROM person_deletions WHERE team_id = $1 AND delete_events
        AND events_deleted_at IS NULL";
    assert_eq!(setup.number(waiting).await, 1, "that of `c`");
    *setup.jobs.0.lock().unwrap() = second;
    erase_all(&setup).await;
    assert_eq!(setup.number(waiting).await, 0);
    assert_eq!(names(&setup).await, [] as [&str; 0]);
    setup.finish().await;
}

#[tokio::test]
async fn erased_ids_are_remembered_as_hashes_while_a_copy_can_come() {
    async fn known(setup: &Setup) -> Vec<(TeamId, Vec<u8>, DateTime<Utc>)> {
        let rows = "SELECT team_id, id_hash, erased_at FROM erased_distinct_ids ORDER BY erased_at";
        let rows = sqlx::query_as(rows).fetch_all(&setup.context.postgres);
        rows.await.unwrap()
    }
    let setup = Setup::new().await;
    let pool = &setup.context.postgres;
    let come = async |ids: &[&str]| {
        let changes = ids.iter().map(|id| change(id, 0, json!({}))).collect();
        setup.apply(changes).await;
    };
    let hash = |id| {
        let hash = setup.context.secrets.erased_id_hash(setup.team(), id);
        hash.to_vec()
    };
    come(&["a", "b", "c", "d"]).await;
    delete(&setup, "a", true).await;
    assert!(known(&setup).await.is_empty(), "no migration is open");

    migration::open(pool).await.unwrap();
    delete(&setup, "b", false).await;
    assert!(known(&setup).await.is_empty(), "its events stay");
    // All ids of a person, also those that were merged into it.
    setup.apply(vec![merge("c", 0, "d", MergeKind::Safe)]).await;
    let access = setup.access(setup.team());
    let deleted = edit::delete(&setup.context, &access, ids(&["c"]), EVENTS).await;
    assert!(deleted.unwrap() >= 1);
    let first = known(&setup).await;
    let mut hashes: Vec<_> = first.iter().map(|row| row.1.clone()).collect();
    let mut expected = vec![hash("c"), hash("d")];
    hashes.sort();
    expected.sort();
    assert_eq!(hashes, expected);
    assert!(first.iter().all(|row| row.0 == setup.team()));

    // It comes back and is deleted again: the later time counts.
    come(&["d"]).await;
    delete(&setup, "d", true).await;
    let second = known(&setup).await;
    assert_eq!(second.len(), 2);
    assert_eq!(second[1].1, hash("d"));
    assert!(second[1].2 > first[0].2);

    // Somebody can still go back to the old instance, and come here again.
    close(pool).await;
    come(&["e", "f"]).await;
    delete(&setup, "e", true).await;
    let purge = async || {
        let stop = tokio_util::sync::CancellationToken::new();
        let job = crate::erase::Purge;
        let done = app_core::jobs::JobHandler::run(&job, &setup.context, Value::Null, stop).await;
        assert!(done.is_ok());
    };
    purge().await;
    assert_eq!(known(&setup).await.len(), 3);
    let later = "UPDATE migration_state SET return_until = return_until - interval '30 days'";
    sqlx::query(later).execute(pool).await.unwrap();
    delete(&setup, "f", true).await;
    assert_eq!(known(&setup).await.len(), 3);
    assert_eq!(migration::forgotten_deletes(pool).await.unwrap(), 0);
    purge().await;
    assert!(known(&setup).await.is_empty(), "the job has removed them");
    // Another copy could bring their events back, until somebody accepts it.
    assert!(migration::forgotten_deletes(pool).await.unwrap() > 0);
    migration::open(pool).await.unwrap();
    assert!(migration::forgotten_deletes(pool).await.unwrap() > 0);
    assert_eq!(migration::forget_deletes(pool, true).await.unwrap(), None);
    migration::accept_forgotten(pool).await.unwrap();
    assert_eq!(migration::forgotten_deletes(pool).await.unwrap(), 0);
    // Somebody gives up the way back at once.
    come(&["g"]).await;
    delete(&setup, "g", true).await;
    close(pool).await;
    assert_eq!(known(&setup).await.len(), 1);
    assert_eq!(
        migration::forget_deletes(pool, true).await.unwrap(),
        Some(1)
    );
    assert!(known(&setup).await.is_empty());
    come(&["h"]).await;
    delete(&setup, "h", true).await;
    assert!(known(&setup).await.is_empty(), "nothing is kept after that");
    setup.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_busy_team_does_not_block_the_others() {
    let setup = Arc::new(Setup::new().await);
    let mut other = hold_team(&setup).await;
    let calls = (0..8).map(|n| {
        let setup = setup.clone();
        tokio::spawn(async move {
            setup
                .apply(vec![change(&n.to_string(), 0, json!({}))])
                .await
        })
    });
    let calls: Vec<_> = calls.collect();
    sleep(Duration::from_millis(300)).await;
    let another = setup.teams[1].id;
    let quick = setup
        .store
        .apply(another, "1", vec![change("p", 0, json!({}))]);
    let quick = timeout(Duration::from_secs(5), quick).await;
    assert!(quick.is_ok(), "all connections wait for the first team");
    // Nor do people wait long for an answer.
    let access = setup.access(setup.team());
    let edit = edit::delete(&setup.context, &access, ids(&["p"]), Also::default());
    let edit = timeout(Duration::from_secs(27), edit).await;
    assert!(
        matches!(edit, Ok(Err(ApiError::Unavailable(_)))),
        "{edit:?}"
    );
    sqlx::query("SELECT pg_advisory_unlock_all()")
        .execute(&mut other)
        .await
        .unwrap();
    for call in calls {
        assert_eq!(call.await.unwrap().len(), 1, "they were only late");
    }
    Arc::into_inner(setup).unwrap().finish().await;
}

/// Nobody in this process waits before it, so the lock in Postgres decides.
#[tokio::test]
async fn waiting_for_another_process_ends() {
    let setup = Setup::new().await;
    let _other = hold_team(&setup).await;
    let access = setup.access(setup.team());
    let edit = edit::delete(&setup.context, &access, ids(&["p"]), Also::default());
    let edit = timeout(Duration::from_secs(27), edit).await;
    assert!(
        matches!(edit, Ok(Err(ApiError::Unavailable(_)))),
        "{edit:?}"
    );
    setup.finish().await;
}

/// A batch of events was seen to take more than 5 seconds.
#[tokio::test]
async fn a_change_waits_for_a_slow_batch() {
    let setup = Setup::new().await;
    setup.apply(vec![change("p", 0, json!({}))]).await;
    let mut other = hold_team(&setup).await;
    let access = setup.access(setup.team());
    let edit = edit::delete(&setup.context, &access, ids(&["p"]), Also::default());
    let batch = async {
        sleep(Duration::from_secs(8)).await;
        let unlock = sqlx::query("SELECT pg_advisory_unlock_all()");
        unlock.execute(&mut other).await.unwrap();
    };
    let (edit, ()) = tokio::join!(edit, batch);
    edit.unwrap();
    setup.finish().await;
}

/// What a call reads about the team is from after its turn has come.
#[tokio::test]
async fn a_call_that_waited_sees_what_happened_meanwhile() {
    let setup = Setup::new().await;
    let team = setup.team();
    let mut other = hold_team(&setup).await;
    let store = setup.store.clone();
    let waits = tokio::spawn(async move {
        let new = vec![copy(Uuid::from_u128(1), &["late"], json!({}))];
        store.import(team, new).await.unwrap()
    });
    sleep(Duration::from_millis(300)).await;
    let before = Utc::now().timestamp_micros();
    // The first event arrives: from now on, copied ids need overrides.
    sqlx::query("INSERT INTO person_batches (team_id, token, results) VALUES ($1, '', '')")
        .bind(team)
        .execute(&mut other)
        .await
        .unwrap();
    other.close().await.unwrap();
    waits.await.unwrap();
    let overrides = setup.latest("override", "distinct_id").await;
    assert_eq!(overrides["late"]["person_id"], json!(Uuid::from_u128(1)));
    setup.apply(vec![change("p", 0, json!({}))]).await;
    let person = person_uuid(team, "p").to_string();
    let version = setup.latest("person", "id").await[&person]["version"].as_i64();
    assert!(version.unwrap() > before);
    setup.finish().await;
}

#[tokio::test]
async fn personal_data_of_deleted_persons() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let secret = json!({"mail": "secret@example.com"});
    let batch = vec![
        change("anon@example.com", 0, secret.clone()),
        change("other", 0, json!({"keep": 1})),
        merge("user", 1, "anon@example.com", MergeKind::Safe),
        change("other", 2, json!({"last": 1})),
    ];
    let first = setup
        .store
        .apply(team, "batch", batch.clone())
        .await
        .unwrap();
    let (pool, clickhouse) = (&setup.context.postgres, &setup.context.clickhouse);
    outbox::flush(pool, clickhouse).await.unwrap();
    delete(&setup, "user", true).await;

    // A repeat still changes nothing, and has the results without the data.
    let again = setup.store.apply(team, "batch", batch).await.unwrap();
    assert_eq!(setup.now("user").await, None);
    for index in [0, 2] {
        assert_eq!(again[index].properties, Arc::new(Properties::new()));
        assert_eq!(again[index].person_id, first[index].person_id);
    }
    assert_eq!((&again[1], &again[3]), (&first[1], &first[3]));

    let payload = setup.jobs.0.lock().unwrap()[0].payload.to_string();
    assert!(!payload.contains("example.com"), "{payload}");
    erase_all(&setup).await;
    let left: String = sqlx::query_scalar("SELECT json_agg(d)::text FROM person_deletions AS d")
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(!left.contains("example.com"), "{left}");

    outbox::flush(pool, clickhouse).await.unwrap();
    let stop = CancellationToken::new();
    erase::purge(&setup.context, &stop)
        .await
        .map_err(|error| error.0)
        .unwrap();
    // Without FINAL: all rows that exist.
    let stored = "SELECT properties FROM persons WHERE team_id = {team:Int64}";
    let stored = json!(rows(&setup, stored).await).to_string();
    assert!(
        !stored.contains("secret") && stored.contains("keep"),
        "{stored}"
    );
    setup.finish().await;
}

/// On the other side the person has another uuid.
#[tokio::test]
async fn an_import_does_not_undo_a_deletion() {
    let setup = Setup::new().await;
    let team = setup.team();
    setup
        .apply(vec![change("a", 0, json!({})), change("b", 0, json!({}))])
        .await;
    delete(&setup, "a", false).await;
    let old = copy(Uuid::from_u128(1), &["a", "a2"], json!({"mail": "secret"}));
    let mut returned = copy(Uuid::from_u128(2), &["a"], json!({"new": 1}));
    returned.created_at = Utc::now() + chrono::TimeDelta::minutes(1);
    let others = copy(Uuid::from_u128(3), &["b"], json!({"x": 1}));
    let report = setup.store.import(team, vec![old, others]).await.unwrap();
    assert_eq!((report.skipped, report.created), (1, 1));
    assert_eq!(setup.now("a").await, None);
    assert_eq!(setup.now("a2").await, None);
    assert_eq!(setup.now("b").await.unwrap().0, Uuid::from_u128(3));
    // Made again over there, after the deletion here.
    let report = setup.store.import(team, vec![returned]).await.unwrap();
    assert_eq!((report.skipped, report.created), (0, 1));
    setup.finish().await;
}

#[tokio::test]
async fn an_import_does_not_undo_a_split() {
    let setup = Setup::new().await;
    let team = setup.team();
    let uuid = Uuid::from_u128(1);
    let old = vec![copy(uuid, &["a", "b", "c"], json!({"x": 1}))];
    setup.store.import(team, old.clone()).await.unwrap();
    split_off(&setup, uuid, "b").await;
    setup.apply(vec![change("b", 1, json!({"own": 1}))]).await;
    let own = Some((person_uuid(team, "b"), json!({"own": 1})));
    assert_eq!(setup.now("b").await, own);
    let report = setup.store.import(team, old).await.unwrap();
    assert_eq!((report.updated, report.merged), (1, 0));
    assert_eq!(setup.now("b").await, own);
    for id in ["a", "c"] {
        assert_eq!(setup.now(id).await, Some((uuid, json!({"x": 1}))), "{id}");
    }
    // A person with only this id is the same one.
    let alone = copy(Uuid::from_u128(2), &["b"], json!({"y": 1}));
    setup.store.import(team, vec![alone]).await.unwrap();
    let both = json!({"own": 1, "y": 1});
    assert_eq!(setup.now("b").await, Some((Uuid::from_u128(2), both)));
    setup.finish().await;
}

/// A person that was split off has its uuid for itself again.
#[tokio::test]
async fn a_split_forgets_the_merge() {
    let setup = Setup::new().await;
    let team = setup.team();
    let uuid = |id: &str| person_uuid(team, id);
    setup
        .apply(vec![change("a", 0, json!({})), change("b", 0, json!({}))])
        .await;
    setup.apply(vec![merge("a", 1, "b", MergeKind::Safe)]).await;
    split_off(&setup, uuid("a"), "b").await;
    assert_eq!(setup.now("b").await.unwrap().0, uuid("b"));
    let merged = "SELECT count(*) FROM merged_persons WHERE team_id = $1";
    assert_eq!(setup.number(merged).await, 0);
    let copy = copy(uuid("b"), &["b"], json!({"x": 1}));
    setup.store.import(team, vec![copy]).await.unwrap();
    assert_eq!(setup.now("b").await, Some((uuid("b"), json!({"x": 1}))));
    assert_eq!(setup.now("a").await, Some((uuid("a"), json!({}))));
    setup.finish().await;
}

#[tokio::test]
async fn a_split_of_very_many_ids() {
    let setup = Setup::new().await;
    let team = setup.team();
    setup.apply(vec![change("a", 0, json!({}))]).await;
    setup
        .execute(
            "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id)
             SELECT $1, 'id' || n, id FROM persons, generate_series(1, 10001) AS n
             WHERE team_id = $1",
        )
        .await;
    let (access, key) = (setup.access(team), Key::Uuid(person_uuid(team, "a")));
    let all = edit::split(&setup.context, &access, key, Split::AllBut(None)).await;
    assert!(matches!(all, Err(ApiError::Invalid { .. })), "{all:?}");
    let some = Split::These((1..=10_000).map(|n| format!("id{n}")).collect());
    edit::split(&setup.context, &access, key, some)
        .await
        .unwrap();
    let persons = "SELECT count(*) FROM persons WHERE team_id = $1";
    assert_eq!(setup.number(persons).await, 10_001);
    setup.finish().await;
}

async fn add_flag(
    connection: &mut sqlx::PgConnection,
    setup: &Setup,
    id: &str,
    flag: &str,
    hash: &str,
) {
    sqlx::query(
        "INSERT INTO flag_hash_key_overrides (team_id, person_id, flag_key, hash_key)
         SELECT team_id, person_id, $3, $4 FROM person_distinct_ids
         WHERE team_id = $1 AND distinct_id = $2",
    )
    .bind(setup.team())
    .bind(id)
    .bind(flag)
    .bind(hash)
    .execute(connection)
    .await
    .unwrap();
}

/// The flags keep a hash key for the known person and the anonymous one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_and_open_flag_overrides() {
    let setup = Setup::new().await;
    setup.apply(vec![change("user", 0, json!({}))]).await;
    setup.apply(vec![change("anon", 0, json!({}))]).await;
    let mut flags = connection(&setup).await;
    add_flag(&mut flags, &setup, "anon", "f", "old").await;
    let mut transaction = flags.begin().await.unwrap();
    add_flag(&mut transaction, &setup, "user", "f", "new").await;
    let store = setup.store.clone();
    let (team, merges) = (
        setup.team(),
        vec![merge("user", 1, "anon", MergeKind::Safe)],
    );
    let merged = tokio::spawn(async move { store.apply(team, "1", merges).await });
    sleep(Duration::from_millis(500)).await;
    add_flag(&mut transaction, &setup, "anon", "g", "new").await;
    transaction.commit().await.unwrap();
    merged.await.unwrap().unwrap();
    assert_eq!(
        flags_of(&setup, "user").await,
        [("f", "new"), ("g", "new")].map(owned)
    );
    setup.finish().await;
}

fn owned((flag, hash): (&str, &str)) -> (String, String) {
    (flag.into(), hash.into())
}

async fn flags_of(setup: &Setup, id: &str) -> Vec<(String, String)> {
    let flags = sqlx::query_as(
        "SELECT flag_key, hash_key FROM flag_hash_key_overrides JOIN person_distinct_ids
             USING (team_id, person_id)
         WHERE team_id = $1 AND distinct_id = $2 ORDER BY flag_key",
    );
    let flags = flags.bind(setup.team()).bind(id);
    flags.fetch_all(&setup.context.postgres).await.unwrap()
}

/// PostHog's own case: `$posthog_cookieless` is no real hash key.
#[tokio::test]
async fn a_real_hash_key_beats_the_cookieless_one() {
    const NONE: &str = "$posthog_cookieless";
    let setup = Setup::new().await;
    setup
        .apply(["t", "s1", "s2"].map(|id| change(id, 0, json!({}))).into())
        .await;
    let mut flags = connection(&setup).await;
    for (id, flag, hash) in [
        ("t", "1 target", NONE),
        ("s1", "1 target", "s1"),
        ("s1", "2 shared", NONE),
        ("s2", "2 shared", "s2"),
        ("t", "3 both", NONE),
        ("s1", "3 both", "s1"),
        ("s2", "3 both", "s2"),
        ("s1", "4 source", NONE),
        ("t", "5 real", "t"),
        ("s1", "5 real", "s1"),
    ] {
        add_flag(&mut flags, &setup, id, flag, hash).await;
    }
    let merges = ["s1", "s2"].map(|id| merge("t", 1, id, MergeKind::Safe));
    setup.apply(merges.into()).await;
    let expected = [
        ("1 target", "s1"),
        ("2 shared", "s2"),
        ("3 both", "s1"),
        ("5 real", "t"),
    ];
    assert_eq!(flags_of(&setup, "t").await, expected.map(owned));
    setup.finish().await;
}

/// Without a lock on the person, the new row would stop the deletion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deletion_and_an_open_flag_override() {
    let setup = Setup::new().await;
    setup.apply(vec![change("p", 0, json!({}))]).await;
    let mut flags = connection(&setup).await;
    let mut transaction = flags.begin().await.unwrap();
    add_flag(&mut transaction, &setup, "p", "f", "x").await;
    let commit = async {
        sleep(Duration::from_millis(500)).await;
        transaction.commit().await.unwrap();
    };
    tokio::join!(delete(&setup, "p", false), commit);
    let left = "SELECT count(*) FROM flag_hash_key_overrides WHERE team_id = $1";
    assert_eq!(setup.number(left).await, 0);
    setup.finish().await;
}

#[tokio::test]
async fn nul_in_the_name_of_an_edited_property() {
    let setup = Setup::new().await;
    setup
        .apply(vec![change("p", 0, json!({"b\u{fffd}": 1}))])
        .await;
    let (access, key) = (
        setup.access(setup.team()),
        Key::Uuid(person_uuid(setup.team(), "p")),
    );
    let set = object(json!({"a\0": 1}));
    edit::set_properties(&setup.context, &access, key, set, vec![])
        .await
        .unwrap();
    let unset = vec!["b\0".to_owned()];
    edit::set_properties(&setup.context, &access, key, Properties::new(), unset)
        .await
        .unwrap();
    assert_eq!(setup.now("p").await.unwrap().1, json!({"a\u{fffd}": 1}));
    setup.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_group_types_wait_for_each_other() {
    let setup = Setup::new().await;
    let project = setup.teams[0].project_id;
    let mut other = connection(&setup).await;
    let mut transaction = other.begin().await.unwrap();
    for statement in [
        "SELECT FROM projects WHERE id = $1 FOR NO KEY UPDATE",
        "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, 0, 'first')",
    ] {
        sqlx::query(statement)
            .bind(project)
            .execute(&mut *transaction)
            .await
            .unwrap();
    }
    let store = setup.store.clone();
    let second = tokio::spawn(async move { store.group_index(project, "second").await });
    sleep(Duration::from_millis(300)).await;
    transaction.commit().await.unwrap();
    assert_eq!(second.await.unwrap().unwrap(), Some(1));

    // Once all five are taken, a sixth does not ask Postgres each time.
    for name in ["c", "d", "e", "sixth"] {
        setup.store.group_index(project, name).await.unwrap();
    }
    let mut transaction = other.begin().await.unwrap();
    let lock = sqlx::query("SELECT FROM projects WHERE id = $1 FOR NO KEY UPDATE");
    lock.bind(project).execute(&mut *transaction).await.unwrap();
    for (name, expected) in [("sixth", None), ("seventh", None), ("first", Some(0))] {
        let index = setup.store.group_index(project, name);
        let index = timeout(Duration::from_secs(1), index).await;
        assert_eq!(index.expect("it waits").unwrap(), expected, "{name}");
    }
    transaction.rollback().await.unwrap();
    setup.finish().await;
}

#[tokio::test]
async fn pages_have_a_size() {
    let setup = Setup::new().await;
    let set = json!({"x": "x".repeat(600_000)});
    let persons = (0..30).map(|n| change(&n.to_string(), 0, set.clone()));
    setup.apply(persons.collect()).await;
    let groups = (0..30).map(|n| GroupChange {
        unread: None,
        type_index: 0,
        key: format!("{n:02}"),
        set: object(set.clone()),
        timestamp: at(0),
    });
    setup
        .store
        .apply_groups(setup.team(), groups.collect())
        .await
        .unwrap();
    let (app, _) = crate::routes().split_for_parts();
    let app = app.with_state(setup.context.clone());
    for path in ["persons?limit=1000", "groups?group_type_index=0&limit=1000"] {
        let mut uri = format!("/api/projects/{}/{path}", setup.team());
        let (mut pages, mut found) = (0, std::collections::HashSet::new());
        loop {
            let request = axum::http::Request::builder().uri(&uri);
            let request = request.header("authorization", format!("Test {}", setup.team()));
            let request = request.body(axum::body::Body::empty()).unwrap();
            let response = tower::ServiceExt::oneshot(app.clone(), request)
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            let body = http_body_util::BodyExt::collect(response.into_body()).await;
            let body = body.unwrap().to_bytes();
            assert!(body.len() < 10_000_000, "{path}: {} bytes", body.len());
            let body: Value = serde_json::from_slice(&body).unwrap();
            for row in body["results"].as_array().unwrap() {
                let key = if path.starts_with('p') {
                    "uuid"
                } else {
                    "group_key"
                };
                assert!(found.insert(row[key].clone()), "twice");
            }
            pages += 1;
            let Some(next) = body["next"].as_str() else {
                break;
            };
            uri = next.split_once("8000").unwrap().1.to_owned();
        }
        assert_eq!(found.len(), 30, "{path}");
        assert!(pages < 6, "{pages}");
    }
    setup.finish().await;
}

/// Also after the clock of the machine was set back.
#[tokio::test]
async fn every_write_has_a_higher_version() {
    let setup = Setup::new().await;
    let team = setup.team();
    let uuid = |id: &str| person_uuid(team, id);
    setup
        .apply(
            ["a", "b", "c", "x"]
                .map(|id| change(id, 0, json!({})))
                .into(),
        )
        .await;
    setup.apply(vec![merge("a", 1, "b", MergeKind::Safe)]).await;
    setup.clock_goes_back().await;
    let group = |n: i64| GroupChange {
        unread: None,
        type_index: 0,
        key: "g".into(),
        set: object(json!({"n": n})),
        timestamp: at(0),
    };
    setup
        .store
        .apply_groups(team, vec![group(1)])
        .await
        .unwrap();
    setup.apply(vec![merge("a", 2, "c", MergeKind::Safe)]).await;
    split_off(&setup, uuid("a"), "b").await;
    setup.apply(vec![change("a", 3, json!({"a": 1}))]).await;
    delete(&setup, "a", false).await;
    delete(&setup, "b", false).await;
    let new = vec![change("a", 4, json!({"new": 1})), change("b", 4, json!({}))];
    setup.apply(new).await;
    let mut joins = change("z", 5, json!({}));
    joins.merge = merge("z", 5, "x", MergeKind::Force).merge;
    setup.apply(vec![joins]).await;
    let returned = copy(uuid("c"), &["c"], json!({}));
    let returned = ImportedPerson {
        created_at: Utc::now() + chrono::TimeDelta::hours(1),
        ..returned
    };
    setup.store.import(team, vec![returned]).await.unwrap();
    setup
        .store
        .apply_groups(team, vec![group(2)])
        .await
        .unwrap();

    let mut last: std::collections::HashMap<(String, String), i64> = Default::default();
    for (kind, row) in setup.outbox().await {
        let key = ["id", "distinct_id", "group_key"]
            .iter()
            .find_map(|key| row[*key].as_str());
        let version = row["version"].as_i64().unwrap();
        let before = last.insert((kind.clone(), key.unwrap().into()), version);
        assert!(
            before.is_none_or(|before| before < version),
            "{kind} {row} after {before:?}"
        );
    }
    let persons = setup.latest("person", "id").await;
    for id in ["a", "b", "c", "x"] {
        assert_eq!(persons[&uuid(id).to_string()]["is_deleted"], 0, "{id}");
    }
    let a = persons[&uuid("a").to_string()]["properties"]
        .as_str()
        .unwrap();
    assert_eq!(plain(&serde_json::from_str(a).unwrap()), json!({"new": 1}));
    setup.finish().await;
}
