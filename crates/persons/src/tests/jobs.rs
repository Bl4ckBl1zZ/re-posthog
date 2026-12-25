//! Jobs that change the stored events. They run alone in the lane's ClickHouse.

use std::time::Duration;

use app_core::jobs::JobError;
use app_core::log::{Consumer, Start, Stream};
use app_core::migration;
use app_core::persons::{MergeKind, PersonStore, person_uuid};
use app_core::testing::MemoryLog;
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::outbox::rows;
use super::support::{EVENTS, Setup, change, merge, personless};
use crate::edit::{self, Also, Selection};
use crate::events::Alone;
use crate::{erase, expire, fold, outbox, sessions};

pub async fn insert(setup: &Setup, events: Vec<Value>) {
    let data: Vec<_> = events.iter().map(Value::to_string).collect();
    let insert = setup
        .context
        .clickhouse
        .statement("INSERT INTO events FORMAT JSONEachRow");
    let insert = insert.setting("max_partitions_per_insert_block", 0);
    insert.insert(data.join("\n").into(), None).await.unwrap();
}

fn time(time: DateTime<Utc>) -> String {
    time.format("%Y-%m-%d %H:%M:%S%.6f").to_string()
}

pub fn event(setup: &Setup, name: &str, id: &str, person: Uuid, at: DateTime<Utc>) -> Value {
    json!({
        "team_id": setup.team(), "uuid": Uuid::new_v4(), "event": name, "distinct_id": id,
        "timestamp": time(at), "created_at": time(Utc::now()), "properties": "{}",
        "person_id": person, "version": Utc::now().timestamp_micros(),
        "session_id": format!("session of {id}"),
    })
}

pub async fn names(setup: &Setup) -> Vec<String> {
    let events = "SELECT event FROM events FINAL WHERE team_id = {team:Int64} ORDER BY event";
    let events = rows(setup, events).await.into_iter();
    events
        .map(|row| row["event"].as_str().unwrap().to_owned())
        .collect()
}

pub async fn close(pool: &PgPool) {
    let mut transaction = pool.begin().await.unwrap();
    migration::close(&mut transaction).await.unwrap();
    transaction.commit().await.unwrap();
}

pub async fn erase_all(setup: &Setup) {
    let jobs = std::mem::take(&mut *setup.jobs.0.lock().unwrap());
    assert!(!jobs.is_empty());
    for job in jobs {
        let handler = crate::jobs()
            .into_iter()
            .find(|handler| handler.kind() == job.kind);
        let handler = handler.unwrap();
        // Like the worker, which tries a job again that asks for it.
        for left in (0..5).rev() {
            let stop = CancellationToken::new();
            let run = handler.run(&setup.context, job.payload.clone(), stop);
            match run.await {
                Err(JobError::Retry(_)) if left > 0 => {}
                done => {
                    done.unwrap();
                    break;
                }
            }
        }
    }
}

#[tokio::test]
async fn events_expire_only_where_someone_asked_for_it() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let person = Uuid::new_v4();
    let now: DateTime<Utc> = "2026-12-23T15:00:00Z".parse().unwrap();
    let days = |n: i64| now - TimeDelta::days(n);
    let events = [
        ("old", days(11)),
        ("last moment", "2026-12-12T23:59:59.999Z".parse().unwrap()),
        ("first moment", "2026-12-13T00:00:00Z".parse().unwrap()),
        ("new", days(1)),
    ];
    let mut rows = vec![];
    for team in [setup.team(), setup.teams[1].id] {
        for (name, at) in &events {
            let mut row = event(&setup, name, "p", person, *at);
            row["team_id"] = json!(team);
            rows.push(row);
        }
    }
    insert(&setup, rows).await;
    let stop = CancellationToken::new();
    let expire = async || expire::expire(&setup.context, now, &stop).await;
    expire().await.map_err(|error| error.0).unwrap();
    assert_eq!(names(&setup).await.len(), 4);

    setup
        .execute("UPDATE teams SET event_retention_days = 10 WHERE id = $1")
        .await;
    // Not while a migration copies and compares events.
    let pool = &setup.context.postgres;
    migration::open(pool).await.unwrap();
    expire().await.map_err(|error| error.0).unwrap();
    close(pool).await;
    assert_eq!(names(&setup).await.len(), 4);
    // Again changes nothing.
    for _ in 0..2 {
        expire().await.map_err(|error| error.0).unwrap();
        assert_eq!(names(&setup).await, ["first moment", "new"]);
    }
    let other = "SELECT toInt32(count()) AS n FROM events WHERE team_id = {team:Int64}";
    let other = setup
        .context
        .clickhouse
        .statement(other)
        .param("team", setup.teams[1].id);
    let other: Vec<Value> = other.rows().await.unwrap();
    assert_eq!(other, [json!({"n": 4})]);
    setup.finish().await;
}

#[tokio::test]
async fn events_of_deleted_persons() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let uuid = |id: &str| person_uuid(team, id);
    let id = "it's \\ \"é\"\n";
    let changes = vec![
        personless("early", 0),
        merge(id, 1, "early", MergeKind::Safe),
        merge(id, 2, "anon", MergeKind::Safe),
        change("other", 3, json!({})),
    ];
    setup.apply(changes).await;
    let (now, day) = (Utc::now(), TimeDelta::days(1));
    let mut future = event(&setup, "future", id, uuid(id), now + day);
    future["created_at"] = json!(time(now - day));
    insert(
        &setup,
        vec![
            event(&setup, "gone", id, uuid(id), now - day * 400),
            event(&setup, "gone", id, uuid(id), now - day),
            // Before the merges.
            event(&setup, "gone", "early", uuid("early"), now - day * 40),
            event(&setup, "gone", "anon", uuid("anon"), now - day * 40),
            event(&setup, "stays", "other", uuid("other"), now - day),
            future,
        ],
    )
    .await;
    let person = Selection::DistinctIds(vec![id.into()]);
    edit::delete(&setup.context, &setup.access(team), person, EVENTS)
        .await
        .unwrap();
    // It comes back before the job runs.
    setup.apply(vec![change("anon", 9, json!({}))]).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    insert(
        &setup,
        vec![event(&setup, "returned", "anon", uuid("anon"), Utc::now())],
    )
    .await;
    erase_all(&setup).await;
    assert_eq!(names(&setup).await, ["future", "returned", "stays"]);
    let done = "SELECT count(*) FROM person_deletions WHERE team_id = $1
        AND events_deleted_at IS NOT NULL";
    assert_eq!(setup.number(done).await, 1);
    setup.finish().await;
}

#[tokio::test]
async fn destinations_forget_deleted_persons() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let changes = vec![
        merge("p@example.com", 1, "anon", MergeKind::Safe),
        change("other", 2, json!({})),
    ];
    setup.apply(changes).await;
    let pool = &setup.context.postgres;
    let destination: Uuid = sqlx::query_scalar(
        "INSERT INTO destinations (team_id, name, template_id) VALUES ($1, 'x', 'webhook')
         RETURNING id",
    )
    .bind(team)
    .fetch_one(pool)
    .await
    .unwrap();
    let deliver = async |id: &str, at: DateTime<Utc>| {
        sqlx::query(
            "INSERT INTO destination_deliveries
                 (destination_id, event_uuid, event, event_timestamp, distinct_id, status)
             VALUES ($1, gen_random_uuid(), 'paid', $2, $3, 'sent')",
        )
        .bind(destination)
        .bind(at)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    };
    let kept = async || -> Vec<String> {
        sqlx::query_scalar(
            "SELECT distinct_id FROM destination_deliveries
             WHERE destination_id = $1 AND distinct_id IS NOT NULL ORDER BY distinct_id",
        )
        .bind(destination)
        .fetch_all(pool)
        .await
        .unwrap()
    };
    let before = Utc::now() - TimeDelta::hours(1);
    for id in ["p@example.com", "anon", "other"] {
        deliver(id, before).await;
    }
    let person = person_uuid(team, "p@example.com");
    let other = person_uuid(team, "other");
    let keys = [
        person.to_string(),
        format!("{person} paid"),
        "p@example.com".into(),
        "anon paid".into(),
        String::new(),
        format!("{other} paid"),
        "another paid".into(),
    ];
    sqlx::query(
        "INSERT INTO destination_masks (destination_id, key, until)
         SELECT $1, key, now() + interval '30 days' FROM unnest($2::text[]) AS key",
    )
    .bind(destination)
    .bind(&keys[..])
    .execute(pool)
    .await
    .unwrap();

    let chosen = Selection::DistinctIds(vec!["anon".into()]);
    edit::delete(&setup.context, &setup.access(team), chosen, EVENTS)
        .await
        .unwrap();
    assert_eq!(kept().await, ["other"]);
    let left: Vec<String> = sqlx::query_scalar(
        "SELECT key FROM destination_masks WHERE destination_id = $1 ORDER BY key COLLATE \"C\"",
    )
    .bind(destination)
    .fetch_all(pool)
    .await
    .unwrap();
    let mut expected = keys[4..].to_vec();
    expected.sort();
    assert_eq!(left, expected);

    // One that was read late, and one of somebody who came back.
    deliver("anon", before).await;
    deliver("p@example.com", Utc::now() + TimeDelta::hours(1)).await;
    erase_all(&setup).await;
    assert_eq!(kept().await, ["other", "p@example.com"]);
    let all = "SELECT count(*) FROM destination_deliveries WHERE destination_id IN
        (SELECT id FROM destinations WHERE team_id = $1)";
    assert_eq!(setup.number(all).await, 5);
    setup.finish().await;
}

#[tokio::test]
async fn recordings_of_deleted_persons() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let changes = vec![
        merge("p", 1, "anon", MergeKind::Safe),
        change("other", 3, json!({})),
    ];
    setup.apply(changes).await;
    let block = async |session: &str, id: &str, at: DateTime<Utc>| {
        let insert = "INSERT INTO replay_blocks (team_id, session_id, block_id, distinct_id, \
            first_timestamp, last_timestamp, expires_at, version) \
            SELECT {team:Int64}, {session:String}, generateUUIDv4(), {id:String}, \
            fromUnixTimestamp64Micro({at:Int64}), fromUnixTimestamp64Micro({at:Int64}), \
            now() + INTERVAL 9 DAY, 1";
        let insert = setup.context.clickhouse.statement(insert);
        let insert = insert.param("team", team).param("session", session);
        let insert = insert.param("id", id).param("at", at.timestamp_micros());
        insert.execute().await.unwrap();
    };
    let yesterday = Utc::now() - TimeDelta::days(1);
    block("before", "anon", yesterday).await;
    block("after", "p", yesterday).await;
    block("of another", "other", yesterday).await;
    block("later", "p", Utc::now() + TimeDelta::hours(1)).await;
    let person = Selection::DistinctIds(vec!["p".into()]);
    let also = Also {
        events: true,
        recordings: true,
    };
    edit::delete(&setup.context, &setup.access(team), person, also)
        .await
        .unwrap();
    let jobs = setup.jobs.0.lock().unwrap().clone();
    let kinds: Vec<_> = jobs
        .iter()
        .map(|job| (job.kind, job.run_at.is_some()))
        .collect();
    let recordings = "persons.delete_recordings";
    assert_eq!(
        kinds,
        [
            ("persons.delete_events", false),
            (recordings, false),
            (recordings, true)
        ]
    );
    // One that arrives after the first look.
    let first = jobs[..2].to_vec();
    let last = jobs[2..].to_vec();
    *setup.jobs.0.lock().unwrap() = first;
    erase_all(&setup).await;
    let waiting = "SELECT coalesce(sum(cardinality(distinct_ids)), 0) FROM person_deletions \
        WHERE team_id = $1";
    assert_eq!(setup.number(waiting).await, 2, "the last look needs them");
    block("on its way", "p", yesterday).await;
    *setup.jobs.0.lock().unwrap() = last;
    erase_all(&setup).await;
    assert_eq!(setup.number(waiting).await, 0);
    let deleted: Vec<String> = sqlx::query_scalar(
        "SELECT session_id FROM recording_deletions WHERE team_id = $1 ORDER BY session_id",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    assert_eq!(deleted, ["after", "before", "on its way"]);
    setup.finish().await;
}

#[tokio::test]
async fn events_that_were_to_stay() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let uuid = |id: &str| person_uuid(team, id);
    let yesterday = Utc::now() - TimeDelta::days(1);
    // First deleted without its events, then `b` returns with a person of its own.
    setup.apply(vec![merge("a", 1, "b", MergeKind::Safe)]).await;
    insert(
        &setup,
        vec![event(&setup, "kept", "b", uuid("a"), yesterday)],
    )
    .await;
    let a = || Selection::DistinctIds(vec!["a".into()]);
    edit::delete(&setup.context, &setup.access(team), a(), Also::default())
        .await
        .unwrap();
    setup.apply(vec![change("b", 5, json!({}))]).await;
    insert(
        &setup,
        vec![event(&setup, "gone", "b", uuid("b"), yesterday)],
    )
    .await;
    // `c` was with `b` once, and has been split off.
    setup
        .apply(vec![merge("b", 6, "c", MergeKind::Force)])
        .await;
    insert(
        &setup,
        vec![event(&setup, "of c", "c", uuid("b"), yesterday)],
    )
    .await;
    let split = edit::Split::These(vec!["c".into()]);
    let key = edit::Key::Uuid(uuid("b"));
    edit::split(&setup.context, &setup.access(team), key, split)
        .await
        .unwrap();
    let b = Selection::DistinctIds(vec!["b".into()]);
    edit::delete(&setup.context, &setup.access(team), b, EVENTS)
        .await
        .unwrap();
    erase_all(&setup).await;
    assert_eq!(names(&setup).await, ["kept", "of c"]);
    setup.finish().await;
}

#[tokio::test]
async fn single_events_and_the_space_on_disk() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let person = person_uuid(setup.team(), "p");
    let old = Utc::now() - TimeDelta::days(70);
    let events = vec![
        event(&setup, "one", "p", person, Utc::now()),
        event(&setup, "two", "p", person, old),
        event(&setup, "three", "p", person, old),
    ];
    insert(&setup, events.clone()).await;
    for gone in &events[..2] {
        let uuid: Uuid = gone["uuid"].as_str().unwrap().parse().unwrap();
        sqlx::query("INSERT INTO event_deletions (team_id, event_uuid) VALUES ($1, $2)")
            .bind(setup.team())
            .bind(uuid)
            .execute(&setup.context.postgres)
            .await
            .unwrap();
    }
    let stop = CancellationToken::new();
    erase::delete_events(&setup.context, &stop)
        .await
        .map_err(|error| error.0)
        .unwrap();
    assert_eq!(names(&setup).await, ["three"]);
    let left = "SELECT count(*) FROM event_deletions WHERE team_id = $1
        AND events_deleted_at IS NULL";
    assert_eq!(setup.number(left).await, 0);

    let marked = "SELECT count() AS n FROM system.parts WHERE database = currentDatabase()
        AND table = 'events' AND active AND has_lightweight_delete AND {team:Int64} > 0";
    assert_ne!(rows(&setup, marked).await[0]["n"], 0);
    erase::purge(&setup.context, &stop)
        .await
        .map_err(|error| error.0)
        .unwrap();
    assert_eq!(rows(&setup, marked).await[0]["n"], 0);
    assert_eq!(names(&setup).await, ["three"]);
    setup.finish().await;
}

/// They are done in the order of their ids, so the first one has the trouble.
#[tokio::test]
async fn one_project_that_fails_does_not_keep_the_others_waiting() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    for team in &setup.teams {
        sqlx::query("INSERT INTO event_deletions (team_id, event_uuid) VALUES ($1, $2)")
            .bind(team.id)
            .bind(Uuid::new_v4())
            .execute(&setup.context.postgres)
            .await
            .unwrap();
    }
    let first = setup.teams.iter().map(|team| team.id).min().unwrap();
    let refuse = format!(
        "ALTER TABLE event_deletions ADD CONSTRAINT broken
         CHECK (team_id <> {first} OR events_deleted_at IS NULL)"
    );
    sqlx::query(sqlx::AssertSqlSafe(refuse))
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    let stop = CancellationToken::new();
    let delete = async || {
        let done = erase::delete_events(&setup.context, &stop).await;
        done.map_err(|error| error.0.to_string())
    };
    let error = delete().await.unwrap_err();
    assert!(error.starts_with("failed for 1 projects"), "{error}");
    let left: Vec<app_core::ids::TeamId> =
        sqlx::query_scalar("SELECT team_id FROM event_deletions WHERE events_deleted_at IS NULL")
            .fetch_all(&setup.context.postgres)
            .await
            .unwrap();
    assert_eq!(left, [first]);
    sqlx::query("ALTER TABLE event_deletions DROP CONSTRAINT broken")
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    delete().await.unwrap();
    setup.finish().await;
}

const OWNERS: &str = "SELECT event, toString(person_id) AS person FROM events FINAL
    WHERE team_id = {team:Int64} ORDER BY event";
const OVERRIDES: &str = "SELECT distinct_id FROM person_overrides FINAL
    WHERE team_id = {team:Int64} ORDER BY distinct_id";

async fn fold_now(setup: &Setup) -> Result<(), String> {
    let stop = CancellationToken::new();
    let done = fold::fold(&setup.context, &stop).await;
    done.map_err(|error| format!("{:?}", error.0))
}

#[tokio::test]
async fn overrides_become_part_of_the_events() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let uuid = |id: &str| person_uuid(team, id);
    let (now, day) = (Utc::now(), TimeDelta::days(1));
    insert(
        &setup,
        vec![
            event(&setup, "1", "b", uuid("b"), now - day * 500),
            event(&setup, "2", "b", uuid("b"), now - day),
            event(&setup, "3", "c", uuid("c"), now - day),
            event(&setup, "4", "a", uuid("a"), now - day),
            event(&setup, "5", "gone", uuid("gone"), now - day),
        ],
    )
    .await;
    let merges = vec![
        change("a", 0, json!({})),
        merge("b", 0, "c", MergeKind::Safe),
        merge("a", 1, "b", MergeKind::Force),
        merge("x", 1, "gone", MergeKind::Force),
    ];
    setup.apply(merges).await;
    let x = Selection::DistinctIds(vec!["x".into()]);
    edit::delete(&setup.context, &setup.access(team), x, Also::default())
        .await
        .unwrap();
    // Twice, as after a crash before the overrides are removed.
    fold_now(&setup).await.unwrap();
    fold_now(&setup).await.unwrap();
    let person = |name: &str, id: &str| json!({"event": name, "person": uuid(id)});
    let expected = [
        person("1", "a"),
        person("2", "a"),
        person("3", "a"),
        person("4", "a"),
        person("5", "gone"),
    ];
    assert_eq!(rows(&setup, OWNERS).await, expected);
    assert_eq!(rows(&setup, OVERRIDES).await, [] as [Value; 0]);

    // The next merge goes on with a higher version.
    setup
        .apply(vec![
            change("z", 2, json!({})),
            merge("z", 2, "a", MergeKind::Force),
        ])
        .await;
    outbox::flush(&setup.context.postgres, &setup.context.clickhouse)
        .await
        .unwrap();
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 3);
    fold_now(&setup).await.unwrap();
    assert_eq!(rows(&setup, OWNERS).await[0], person("1", "z"));
    setup.finish().await;
}

#[tokio::test]
async fn folding_waits_for_events_on_their_way() {
    let mut setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let log = std::sync::Arc::new(MemoryLog::default());
    setup.context.log = log.clone();
    let (stream, consumer) = (Stream::Events, Consumer::Ingest);
    let log = &setup.context.log;
    log.register(stream, consumer, Start::Oldest).await.unwrap();
    log.append(stream, vec!["x".into()]).await.unwrap();
    log.prepare(stream, consumer, 1).await.unwrap();
    // The person of this event was decided before the merge, but it is stored later.
    let team = setup.team();
    let late = event(&setup, "late", "b", person_uuid(team, "b"), Utc::now());
    setup.apply(vec![merge("a", 0, "b", MergeKind::Safe)]).await;
    let store = async {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        insert(&setup, vec![late]).await;
        log.commit(stream, consumer, 1).await.unwrap();
    };
    let (folded, ()) = tokio::join!(fold_now(&setup), store);
    folded.unwrap();
    let expected = json!({"event": "late", "person": person_uuid(team, "a")});
    assert_eq!(rows(&setup, OWNERS).await, [expected]);
    setup.finish().await;
}

#[tokio::test]
async fn a_merge_while_folding_keeps_its_override() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let team = setup.team();
    let person = person_uuid(team, "b");
    insert(&setup, vec![event(&setup, "1", "b", person, Utc::now())]).await;
    setup.apply(vec![merge("a", 0, "b", MergeKind::Safe)]).await;
    let more = async {
        for n in 0..40 {
            setup
                .apply(vec![merge(&format!("t{n}"), 0, "b", MergeKind::Force)])
                .await;
            let (pool, clickhouse) = (&setup.context.postgres, &setup.context.clickhouse);
            outbox::flush(pool, clickhouse).await.unwrap();
        }
    };
    let (folded, ()) = tokio::join!(fold_now(&setup), more);
    folded.unwrap();
    let now = setup.store.person(team, "b").await.unwrap().unwrap().uuid;
    let resolved = "SELECT toString(if(o.version > 0, o.person_id, e.person_id)) AS person
        FROM events AS e LEFT JOIN (SELECT * FROM person_overrides FINAL
            WHERE team_id = {team:Int64} AND is_deleted = 0) AS o USING (distinct_id)
        WHERE e.team_id = {team:Int64}";
    assert_eq!(rows(&setup, resolved).await, [json!({"person": now})]);
    setup.finish().await;
}

#[tokio::test]
async fn no_folding_during_a_migration() {
    let mut setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    setup.context.log = std::sync::Arc::new(MemoryLog::default());
    let (stream, consumer) = (Stream::Events, Consumer::Ingest);
    let (log, pool) = (&setup.context.log, &setup.context.postgres);
    log.register(stream, consumer, Start::Oldest).await.unwrap();
    log.append(stream, vec!["x".into()]).await.unwrap();
    let person = person_uuid(setup.team(), "b");
    insert(&setup, vec![event(&setup, "1", "b", person, Utc::now())]).await;
    setup
        .apply(vec![
            change("a", 0, json!({})),
            merge("a", 0, "b", MergeKind::Safe),
        ])
        .await;
    outbox::flush(pool, &setup.context.clickhouse)
        .await
        .unwrap();

    assert!(!migration::is_open(pool).await.unwrap());
    migration::open(pool).await.unwrap();
    migration::open(pool).await.unwrap();
    fold_now(&setup).await.unwrap();
    let unchanged = [json!({"event": "1", "person": person})];
    assert_eq!(rows(&setup, OWNERS).await, unchanged);
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 1);

    // It begins while the fold waits for events that are on their way.
    close(pool).await;
    log.prepare(stream, consumer, 1).await.unwrap();
    let begin = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        migration::open(pool).await.unwrap();
        log.commit(stream, consumer, 1).await.unwrap();
    };
    let (folded, ()) = tokio::join!(fold_now(&setup), begin);
    folded.unwrap();
    let folded = [json!({"event": "1", "person": person_uuid(setup.team(), "a")})];
    assert_eq!(rows(&setup, OWNERS).await, folded, "that is no harm");
    assert_eq!(
        rows(&setup, OVERRIDES).await.len(),
        1,
        "copied events need it"
    );

    // Nobody can begin while overrides are being removed.
    close(pool).await;
    let mut transaction = pool.begin().await.unwrap();
    assert!(!migration::is_open(&mut *transaction).await.unwrap());
    let mut other = pool.begin().await.unwrap();
    let limit = sqlx::query("SET LOCAL lock_timeout = '300ms'");
    limit.execute(&mut *other).await.unwrap();
    assert!(migration::open(&mut *other).await.is_err());
    other.rollback().await.unwrap();
    transaction.rollback().await.unwrap();
    fold_now(&setup).await.unwrap();
    assert_eq!(rows(&setup, OVERRIDES).await.len(), 0);
    setup.finish().await;
}

/// Later events have the right person already, also if it is not the one of the
/// override that was copied.
#[tokio::test]
async fn folding_leaves_later_events() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let uuid = |id: &str| person_uuid(setup.team(), id);
    setup.apply(vec![merge("a", 0, "b", MergeKind::Safe)]).await;
    let mut later = event(&setup, "later", "b", uuid("c"), Utc::now());
    later["created_at"] = json!(time(Utc::now() + TimeDelta::minutes(5)));
    let earlier = event(&setup, "earlier", "b", uuid("b"), Utc::now());
    insert(&setup, vec![earlier, later]).await;
    fold_now(&setup).await.unwrap();
    let expected = [
        json!({"event": "earlier", "person": uuid("a")}),
        json!({"event": "later", "person": uuid("c")}),
    ];
    assert_eq!(rows(&setup, OWNERS).await, expected);
    setup.finish().await;
}

/// The process ended while ClickHouse worked, and the table that the change needs is
/// gone. That would hold up every later change.
#[tokio::test]
async fn folding_after_a_run_that_was_cut_off() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let uuid = |id: &str| person_uuid(setup.team(), id);
    let run = async |sql: String| {
        let statement = setup.context.clickhouse.statement(sql);
        statement.execute().await.unwrap();
    };
    insert(&setup, vec![event(&setup, "1", "b", uuid("b"), Utc::now())]).await;
    setup.apply(vec![merge("a", 0, "b", MergeKind::Safe)]).await;
    let (table, database) = (fold::TABLE, &setup.context.config.clickhouse.database);
    run(format!(
        "CREATE TABLE {table} (key String, person_id UUID) ENGINE = Join(ANY, LEFT, key)"
    ))
    .await;
    run("SYSTEM STOP MERGES events".into()).await;
    run(format!(
        "ALTER TABLE events
         UPDATE person_id = joinGet('{database}.{table}', 'person_id', distinct_id)
         WHERE team_id = {}",
        setup.team()
    ))
    .await;
    run(format!("DROP TABLE {table} SYNC")).await;
    run("SYSTEM START MERGES events".into()).await;
    fold_now(&setup).await.unwrap();
    let expected = [json!({"event": "1", "person": uuid("a")})];
    assert_eq!(rows(&setup, OWNERS).await, expected);
    setup.finish().await;
}

/// What a program does to events by itself, and what is left after a crash.
#[tokio::test]
async fn sessions_follow_their_events() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let stop = CancellationToken::new();
    let run = async |sql: &str| {
        let statement = clickhouse.statement(sql.replace("TEAM", &team.to_string()));
        statement.execute().await.unwrap()
    };
    let keep = async || {
        let kept = sessions::keep(&setup.context, &stop).await;
        kept.map_err(|error| error.0).unwrap();
    };
    let is_ready = async || !run("SELECT 1 FROM sessions_ready LIMIT 1").await.is_empty();
    let (now, person) = (Utc::now(), Uuid::new_v4());
    // They arrived long enough ago for the daily check.
    let page = |id: &str, ago: i64| {
        let mut page = event(&setup, "$pageview", id, person, now - TimeDelta::hours(ago));
        page["created_at"] = json!(time(now - TimeDelta::hours(2)));
        page
    };
    insert(&setup, vec![page("a", 30), page("a", 2), page("b", 3)]).await;
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");

    // Events from before the table: queries wait until it is filled.
    run("TRUNCATE TABLE sessions").await;
    sessions::forget(clickhouse).await.unwrap();
    assert_ne!(sessions::wrong(clickhouse, team).await, "0");
    keep().await;
    assert!(is_ready().await);
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");

    // As after migration 0015: the table can be used, but the sessions have no counts yet.
    let counted = async || {
        let sql =
            "SELECT sum(length(views)) FROM (SELECT * FROM sessions FINAL WHERE team_id = TEAM)";
        String::from_utf8(run(sql).await.to_vec()).unwrap()
    };
    let all = counted().await;
    assert_eq!(all, "3\n");
    run(
        "ALTER TABLE sessions UPDATE views = [], clicks = [], screens = [], urls = [] \
         WHERE team_id = TEAM SETTINGS mutations_sync = 1",
    )
    .await;
    run("TRUNCATE TABLE sessions_ready").await;
    run("INSERT INTO sessions_ready (ready_at) VALUES (now64(6, 'UTC'))").await;
    assert_eq!(counted().await, "0\n");
    // The daily check does not take that for a mistake.
    let checked = sessions::check(&setup.context, &stop).await;
    assert_eq!(checked.map_err(|error| error.0).unwrap(), 0);
    assert_eq!(counted().await, "0\n");
    keep().await;
    assert_eq!(counted().await, all);
    // Without a merge, all old sessions would have two rows for good.
    let rows = "SELECT count() - uniqExact(apart, day, session_key, distinct_id) FROM sessions
         WHERE team_id = TEAM";
    assert_eq!(run(rows).await, "0\n");
    assert!(
        !run("SELECT 1 FROM sessions_ready WHERE has_counts")
            .await
            .is_empty()
    );
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    // A second time, as after a stop in the middle, changes nothing.
    run("ALTER TABLE sessions_ready DELETE WHERE has_counts SETTINGS mutations_sync = 1").await;
    keep().await;
    assert_eq!(counted().await, all);
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");

    // A later version of an event has other values.
    let mut changed = page("c", 5);
    changed["properties"] = json!({"$current_url": "https://old.com/"})
        .to_string()
        .into();
    changed["version"] = json!(1);
    insert(&setup, vec![changed.clone()]).await;
    changed["properties"] = json!({"$current_url": "https://new.com/"})
        .to_string()
        .into();
    changed["version"] = json!(2);
    changed["created_at"] = json!(time(now - TimeDelta::hours(4)));
    insert(&setup, vec![changed]).await;
    // And a view that failed.
    run("INSERT INTO sessions (day, team_id, session_key, distinct_id) VALUES (today(), TEAM, 5, 'x')").await;
    assert_ne!(sessions::wrong(clickhouse, team).await, "0");
    let check = async || {
        let checked = sessions::check(&setup.context, &stop).await;
        checked.map_err(|error| error.0).unwrap()
    };
    assert!(check().await >= 2);
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    assert_eq!(check().await, 0);

    // A crash between the deletion and the sessions.
    let all = format!("team_id = {team}");
    sessions::mark(clickhouse, &all).execute().await.unwrap();
    run("DELETE FROM events WHERE team_id = TEAM AND distinct_id = 'a'").await;
    assert_ne!(sessions::wrong(clickhouse, team).await, "0");
    keep().await;
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    let left = run("SELECT count() FROM sessions WHERE team_id = TEAM AND distinct_id = 'a'").await;
    assert_eq!(left, "0\n");

    // The ingestion could not write one of long ago, which the daily check does not see.
    insert(&setup, vec![page("old", 24 * 40)]).await;
    run("DELETE FROM sessions WHERE team_id = TEAM AND day < today() - 30").await;
    assert_eq!(sessions::wrong(clickhouse, team).await, "1");
    assert_eq!(check().await, 0);
    assert_eq!(sessions::wrong(clickhouse, team).await, "1");
    run("INSERT INTO sessions_changed (day, team_id, session_key) SELECT toDate(timestamp), team_id,
         cityHash64(session_id) FROM events WHERE team_id = TEAM AND distinct_id = 'old'").await;
    keep().await;
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");

    // A migration, and all sessions again after it.
    migration::open(&setup.context.postgres).await.unwrap();
    keep().await;
    assert!(!is_ready().await);
    close(&setup.context.postgres).await;
    keep().await;
    assert!(is_ready().await);
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    setup.finish().await;
}

/// Events that arrive while sessions are made again are neither lost nor counted twice.
#[tokio::test]
async fn sessions_are_made_again_while_events_arrive() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let person = Uuid::new_v4();
    let all = format!("team_id = {team}");
    let now = Utc::now();
    let arriving = async {
        for number in 0..60 {
            let id = format!("p{}", number % 3);
            let at = now - TimeDelta::seconds(600 - number);
            insert(&setup, vec![event(&setup, "$pageview", &id, person, at)]).await;
        }
    };
    let again = async {
        for _ in 0..3 {
            sessions::mark(clickhouse, &all).execute().await.unwrap();
            // Tried again by the next run, if an event came at the wrong moment.
            let _ = sessions::keep(&setup.context, &CancellationToken::new()).await;
        }
    };
    tokio::join!(arriving, again);
    let kept = sessions::keep(&setup.context, &CancellationToken::new()).await;
    kept.map_err(|error| error.0).unwrap();
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    setup.finish().await;
}

/// Each round makes ClickHouse look at the whole table.
#[tokio::test]
async fn sessions_of_many_days_are_made_again_in_few_rounds() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let (person, now) = (Uuid::new_v4(), Utc::now());
    let run = async |sql: &str| {
        let statement = clickhouse.statement(sql.replace("TEAM", &team.to_string()));
        let answer = statement.execute().await.unwrap();
        String::from_utf8_lossy(&answer).trim().to_owned()
    };
    let keep = async || {
        let kept = sessions::keep(&setup.context, &CancellationToken::new()).await;
        kept.map_err(|error| error.0).unwrap();
    };
    keep().await;
    // Two people, and one session of each that goes on for 40 days.
    let events = (0..40).flat_map(|day| {
        let at = now - TimeDelta::days(day);
        ["gone", "stays"].map(|id| event(&setup, "$pageview", id, person, at))
    });
    insert(&setup, events.collect()).await;
    let theirs = format!("team_id = {team} AND distinct_id = 'gone'");
    sessions::mark(clickhouse, &theirs).execute().await.unwrap();
    // Not one of the marked, so it must not be touched.
    run("INSERT INTO sessions (day, team_id, session_key, distinct_id) VALUES (today(), TEAM, 5, 'x')").await;
    run("DELETE FROM events WHERE team_id = TEAM AND distinct_id = 'gone'").await;
    let changes = "SELECT count() FROM system.mutations WHERE database = currentDatabase()
        AND table IN ('sessions', 'sessions_changed')";
    let before: i64 = run(changes).await.parse().unwrap();
    keep().await;
    let rounds = run(changes).await.parse::<i64>().unwrap() - before;
    assert!((1..=6).contains(&rounds), "{rounds} changes");
    let left = run(
        "SELECT distinct_id, count() FROM sessions FINAL WHERE team_id = TEAM
        GROUP BY distinct_id ORDER BY distinct_id FORMAT CSV",
    );
    assert_eq!(left.await, "\"stays\",40\n\"x\",1");
    assert_eq!(run("SELECT count() FROM sessions_changed").await, "0");
    setup.finish().await;
}

/// Somebody goes on in a session while its events are deleted.
#[tokio::test]
async fn a_session_in_use_does_not_hold_up_the_others() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let person = Uuid::new_v4();
    let stop = CancellationToken::new();
    let keep = async || {
        let kept = sessions::keep(&setup.context, &stop).await;
        kept.map_err(|error| error.0)
    };
    keep().await.unwrap();
    let old = Utc::now() - TimeDelta::minutes(5);
    insert(&setup, vec![event(&setup, "old", "a", person, old)]).await;
    let theirs = format!("team_id = {team}");
    sessions::mark(clickhouse, &theirs).execute().await.unwrap();
    let delete = format!("DELETE FROM events WHERE {theirs}");
    clickhouse.statement(delete).execute().await.unwrap();
    let is_over = std::sync::atomic::AtomicBool::new(false);
    let in_use = async {
        while !is_over.load(std::sync::atomic::Ordering::Relaxed) {
            insert(
                &setup,
                vec![event(&setup, "$pageview", "a", person, Utc::now())],
            )
            .await;
        }
    };
    let again = async {
        let kept = keep().await;
        is_over.store(true, std::sync::atomic::Ordering::Relaxed);
        kept
    };
    let (_, kept) = tokio::join!(in_use, again);
    kept.unwrap();
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    setup.finish().await;
}

/// Sessions are marked before their events are stored, and between them, while the tables
/// are merged. None may be missing afterwards, unless it is still marked.
#[tokio::test]
async fn sessions_whose_events_are_on_their_way_stay() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let run = async |sql: &str| -> i64 {
        let statement = clickhouse.statement(sql.replace("TEAM", &team.to_string()));
        let answer = statement.execute().await.unwrap();
        String::from_utf8_lossy(&answer).trim().parse().unwrap_or(0)
    };
    let stop = CancellationToken::new();
    let keep = async || sessions::keep(&setup.context, &stop).await.is_ok();
    assert!(keep().await);
    let (now, person) = (Utc::now(), Uuid::new_v4());
    let is_over = std::sync::atomic::AtomicBool::new(false);
    let go_on = || !is_over.load(std::sync::atomic::Ordering::Relaxed);
    let arriving = async |lane: i64| {
        let mut number = 0;
        while go_on() {
            for second in [0, 1] {
                run(&format!(
                    "INSERT INTO sessions_changed (day, team_id, session_key)
                     VALUES ('{}', TEAM, cityHash64('session of {lane}-{number}'))",
                    now.date_naive()
                ))
                .await;
                let at = now + TimeDelta::microseconds((number * 2 + second) * 4 + lane);
                let id = format!("{lane}-{number}");
                insert(&setup, vec![event(&setup, "$pageview", &id, person, at)]).await;
            }
            number += 1;
        }
    };
    let merging = async {
        while go_on() {
            for table in ["events", "sessions"] {
                run(&format!("OPTIMIZE TABLE {table} FINAL")).await;
            }
        }
    };
    let again = async {
        let mut done = 0;
        for _ in 0..8 {
            // Without a mark it would have nothing to do.
            while run("SELECT count() FROM sessions_changed WHERE team_id = TEAM").await < 5 {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            done += i32::from(keep().await);
        }
        is_over.store(true, std::sync::atomic::Ordering::Relaxed);
        done
    };
    let (_, _, _, (), done) = tokio::join!(arriving(0), arriving(1), arriving(2), merging, again);
    assert!(done >= 4, "only {done} times");
    // No other run before this, which could make good what was lost.
    let unmarked =
        "session_key NOT IN (SELECT session_key FROM sessions_changed WHERE team_id = TEAM)";
    let checked = run(&format!(
        "SELECT uniqExact(session_key) FROM sessions WHERE team_id = TEAM AND {unmarked}"
    ))
    .await;
    assert!(checked > 20, "only {checked} sessions");
    let wrong = run(&format!(
        "SELECT count() FROM (
             SELECT cityHash64(session_id) AS session_key, uniqExact(uuid) AS events
             FROM events WHERE team_id = TEAM GROUP BY session_key) AS e
         LEFT JOIN (
             SELECT session_key, length(groupUniqArrayArray(pages)) AS pages
             FROM sessions WHERE team_id = TEAM GROUP BY session_key) AS s USING (session_key)
         WHERE events != pages AND {unmarked}"
    ))
    .await;
    assert_eq!(wrong, 0, "of {checked}");
    assert!(keep().await);
    assert_eq!(sessions::wrong(clickhouse, team).await, "0");
    setup.finish().await;
}

/// A server that was stopped while it made sessions leaves that to ClickHouse, which goes on.
/// Whoever changes events next must not be overtaken by these older sessions.
#[tokio::test]
async fn changes_wait_for_sessions_that_are_still_being_made() {
    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let clickhouse = &setup.context.clickhouse;
    let team = setup.team();
    let count = async || {
        let sql = format!("SELECT count() FROM sessions WHERE team_id = {team}");
        let rows = clickhouse.statement(sql).execute().await.unwrap();
        String::from_utf8_lossy(&rows).trim().to_owned()
    };
    let making = clickhouse.statement(format!(
        "INSERT INTO sessions (team_id, day, session_key, distinct_id)
         SELECT {team}, today(), number, toString(sleepEachRow(1)) FROM numbers(4)
         SETTINGS max_block_size = 1"
    ));
    let changing = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(count().await, "0", "it is still being made");
        let alone = Alone::wait(&setup.context, &CancellationToken::new()).await;
        let _lock = alone.map_err(|error| error.0).unwrap();
        assert_eq!(count().await, "4");
    };
    let (made, ()) = tokio::join!(making.execute(), changing);
    made.unwrap();
    setup.finish().await;
}

/// A list of the newest sessions takes several queries. Sessions that are made again between
/// two of them are not missing.
#[tokio::test]
async fn a_list_of_sessions_is_whole_while_they_are_made_again() {
    use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
    use app_query::{engine::Engine, execute::Database};

    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let context = &setup.context;
    let team = setup.team();
    let stop = CancellationToken::new();
    let person = Uuid::new_v4();
    let now = Utc::now();
    // More than the first look has, in 5 of 30 days.
    let events = (0..2_600).map(|n| {
        let at = now - TimeDelta::seconds(3600 + n * 160);
        event(&setup, "$pageview", &format!("p{n}"), person, at)
    });
    insert(&setup, events.collect()).await;
    let keep = async || {
        let kept = sessions::keep(context, &stop).await;
        kept.map_err(|error| error.0).unwrap();
    };
    keep().await;
    let engine = Engine::new(
        context.postgres.clone(),
        Database::of(context),
        context.teams.clone(),
        context.persons.clone(),
        1_000_000,
    );
    let page = async || {
        let query = json!({"kind": "SessionsQuery", "select": ["session_id"], "after": "-30d",
            "event": "$pageview", "orderBy": ["$start_timestamp DESC"], "limit": 10,
            "offset": 1_000});
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        engine.run(team, request).await.unwrap().results
    };
    let expected: Vec<Value> = (1_000..1_010)
        .map(|n| json!([format!("session of p{n}")]))
        .collect();
    assert_eq!(page().await, json!(expected));
    let done = std::cell::Cell::new(false);
    let deleting = async {
        for _ in 0..3 {
            let all = format!("team_id = {team}");
            sessions::mark(&context.clickhouse, &all)
                .execute()
                .await
                .unwrap();
            keep().await;
        }
        done.set(true);
    };
    let reading = async {
        while !done.get() {
            assert_eq!(page().await, json!(expected));
        }
    };
    tokio::join!(deleting, reading);
    setup.finish().await;
}

/// A query during a deletion has the numbers from before it or from after it.
#[tokio::test]
async fn nobody_sees_a_part_of_the_sessions() {
    use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
    use app_query::{engine::Engine, execute::Database};

    let setup = Setup::new().await;
    let _alone = setup.clickhouse_alone().await;
    let context = &setup.context;
    let team = setup.team();
    let stop = CancellationToken::new();
    let person = Uuid::new_v4();
    let now = Utc::now();
    let events = (0..400).map(|n| {
        let at = now - TimeDelta::seconds(3600 + n);
        event(&setup, "$pageview", &format!("p{}", n % 200), person, at)
    });
    insert(&setup, events.collect()).await;
    let keep = async || {
        let kept = sessions::keep(context, &stop).await;
        kept.map_err(|error| error.0).unwrap();
    };
    keep().await;
    let engine = Engine::new(
        context.postgres.clone(),
        Database::of(context),
        context.teams.clone(),
        context.persons.clone(),
        1_000_000,
    );
    let count = async || {
        let query = json!({"kind": "HogQLQuery", "query": "SELECT count() FROM sessions"});
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        engine.run(team, request).await.unwrap().results[0][0].clone()
    };
    assert_eq!(count().await, 200);
    let done = std::cell::Cell::new(false);
    let deleting = async {
        for _ in 0..3 {
            let all = format!("team_id = {team}");
            sessions::mark(&context.clickhouse, &all)
                .execute()
                .await
                .unwrap();
            keep().await;
        }
        done.set(true);
    };
    let reading = async {
        let mut asked = 0;
        while !done.get() {
            assert_eq!(count().await, 200);
            asked += 1;
        }
        asked
    };
    let ((), asked) = tokio::join!(deleting, reading);
    assert!(asked > 50, "only {asked} questions");
    setup.finish().await;
}
