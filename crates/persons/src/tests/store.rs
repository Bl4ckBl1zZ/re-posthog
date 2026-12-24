//! What the contract check cannot see.

use std::sync::Arc;

use app_core::persons::{
    GroupChange, ImportedPerson, MAX_PROPERTIES_BYTES, MergeKind, MergeRefusal, PersonMode,
    PersonResult, PersonStore, Room, Unread, person_uuid,
};
use app_core::testing::check_person_store_contract;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{EVENTS, Setup, at, change, merge, object, personless, plain, unread};
use crate::edit::{self, Also, Selection};
use crate::work::{Need, PART_BYTES};

#[tokio::test]
async fn keeps_the_contract() {
    let setup = Setup::new().await;
    check_person_store_contract(&setup.store, &setup.teams).await;
    setup.finish().await;
}

#[tokio::test]
async fn keeps_the_contract_in_small_parts() {
    let setup = Setup::new().await;
    let store = setup.store.with_parts_of(1);
    check_person_store_contract(&store, &setup.teams).await;
    setup.finish().await;
}

/// Persons `p1`, `p2` and so on, whose properties need 600 KB as text.
async fn add_large_persons(setup: &Setup, count: i32) {
    for statement in [
        "INSERT INTO persons (team_id, uuid, created_at, properties)
         SELECT $1, gen_random_uuid(), now(), jsonb_build_object('id', 'p' || n,
             'text', repeat('x', 600000)) FROM generate_series(1, $2) AS n",
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
         SELECT $1, properties->>'id', id, 0 FROM persons WHERE team_id = $1 AND $2 > 0",
    ] {
        let insert = sqlx::query(statement).bind(setup.team()).bind(count);
        insert.execute(&setup.context.postgres).await.unwrap();
    }
}

/// Anyone with the public token can make such persons, and then send one small event for
/// each of them.
#[tokio::test]
async fn a_batch_of_many_large_persons_does_not_fill_the_memory() {
    let setup = Setup::new().await;
    add_large_persons(&setup, 300).await;
    let ids: Vec<_> = (1..=300).map(|n| format!("p{n}")).collect();
    let need = |id| Need {
        ids: vec![id],
        adds: 0,
    };
    let needs: Vec<_> = ids.iter().map(|id| need(id.as_str())).collect();
    let mut work = setup.store.begin(setup.team()).await.unwrap();
    let loaded = work.load_first(&needs, PART_BYTES).await.unwrap();
    assert_eq!(loaded, PART_BYTES / 600_000);
    drop(work);

    let mut changes: Vec<_> = ids
        .iter()
        .map(|id| change(id, 0, json!({"n": 1})))
        .collect();
    changes.push(change("small", 0, json!({"n": 1})));
    changes.push(change("p300", 0, json!({"n": 2})));
    let apply = || setup.store.apply(setup.team(), "large", changes.clone());
    let results = apply().await.unwrap();
    let shown = |result: &&PersonResult| result.properties.contains_key("text");
    let shown = results.iter().filter(shown).count();
    assert!((100..115).contains(&shown), "64 MB of them, not {shown}");
    assert_eq!(
        results[300].properties["n"], 1,
        "a small one is always shown"
    );
    assert_eq!(apply().await.unwrap(), results, "the same again");
    let changed = "SELECT count(*) FROM persons WHERE team_id = $1 AND properties ? 'n'";
    assert_eq!(setup.number(changed).await, 301);
    assert_eq!(setup.now("p300").await.unwrap().1["n"], 2);
    setup.finish().await;
}

/// Three projects in one batch, each with two large persons and a small one.
#[tokio::test]
async fn the_projects_of_a_batch_share_the_room() {
    let setup = Setup::new().await;
    let mut teams: Vec<_> = setup.teams.iter().map(|team| team.id).collect();
    teams.push(app_core::testing::new_team(&setup.context).await.id);
    let large = json!({"text": "x".repeat(400_000)});
    let changes = vec![
        change("p", 0, large.clone()),
        change("q", 0, large),
        change("small", 0, json!({"n": 1})),
    ];
    let mut room = Room {
        bytes: 1_000_000,
        ..Room::default()
    };
    let mut results = vec![];
    for team in &teams {
        let apply = setup
            .store
            .apply_within(*team, "b", changes.clone(), &mut room);
        results.push(apply.await.unwrap());
    }
    let shown = |result: &PersonResult| result.properties.contains_key("text");
    let shown: Vec<_> = results
        .iter()
        .map(|all| [shown(&all[0]), shown(&all[1])])
        .collect();
    assert_eq!(shown, [[true, true], [true, false], [false, false]]);
    assert!(results.iter().all(|all| all[2].properties["n"] == 1));
    assert!(room.is_full() && room.hidden == 3);
    // The same again, as after a crash: what was shown takes its room again.
    let mut room = Room {
        bytes: 1_000_000,
        ..Room::default()
    };
    for (team, results) in teams.iter().zip(&results) {
        let again = setup
            .store
            .apply_within(*team, "b", changes.clone(), &mut room);
        assert_eq!(&again.await.unwrap(), results);
    }
    assert!(room.is_full());
    setup.finish().await;
}

/// The ids get large persons only in the course of the batch.
#[tokio::test]
async fn new_ids_of_large_persons_are_changed_in_parts() {
    let setup = Setup::new().await;
    add_large_persons(&setup, 40).await;
    let new = |n: i32| format!("new{n}");
    let joins = (1..=40).map(|n| merge(&new(n), 0, &format!("p{n}"), MergeKind::Safe));
    let mut changes: Vec<_> = joins.collect();
    changes.extend((1..=40).map(|n| change(&new(n), 1, json!({"n": n}))));
    let results = setup.apply(changes).await;
    for n in 1..=40 {
        let (joined, later) = (&results[n - 1], &results[n + 39]);
        assert_eq!(joined.person_id, later.person_id);
        assert_eq!(later.properties["n"], n);
        assert_eq!(later.properties["id"], format!("p{n}"));
    }
    setup.finish().await;
}

/// Each change of a batch once measured and copied all properties of its group.
#[tokio::test]
async fn many_changes_of_a_large_group() {
    let setup = Setup::new().await;
    let group = |key: &str, set: Value| GroupChange {
        unread: None,
        type_index: 0,
        key: key.into(),
        set: object(set),
        timestamp: at(0),
    };
    let many = (0..30_000).map(|n| (format!("key{n}"), json!(n)));
    let large = Value::Object(many.collect());
    let apply = async |store: &crate::PgPersons, changes| {
        store.apply_groups(setup.team(), changes).await.unwrap();
    };
    apply(&setup.store, vec![group("g", large)]).await;
    let mut changes: Vec<_> = (0..10_000).map(|n| group("g", json!({"n": n}))).collect();
    changes.push(group("g", json!({"text": "x".repeat(600_000)})));
    changes.push(group("g", json!({"key1": "last"})));
    let started = std::time::Instant::now();
    apply(&setup.store, changes).await;
    let taken = started.elapsed();
    assert!(taken < std::time::Duration::from_secs(8), "{taken:?}");
    let now = setup.store.group_properties(setup.team(), 0, "g").await;
    let now = now.unwrap().unwrap();
    assert_eq!((&now["n"], &now["key1"]), (&json!(9_999), &json!("last")));
    assert!(!now.contains_key("text"), "it would be too large");

    // Several groups in parts of one each.
    let parts = setup.store.with_parts_of(1);
    let keys = ["a", "b", "c", "g"];
    for n in 0..2 {
        let changes = keys.iter().map(|key| group(key, json!({"part": n})));
        apply(&parts, changes.collect()).await;
    }
    let rows = setup.latest("group", "group_key").await;
    for key in keys {
        let found = setup.store.group_properties(setup.team(), 0, key).await;
        assert_eq!(found.unwrap().unwrap()["part"], 1);
        let row = rows[key]["properties"].as_str().unwrap();
        assert!(row.contains(r#""part":1"#), "{key}");
    }
    setup.finish().await;
}

#[tokio::test]
async fn illegal_ids_are_not_merged_and_not_identified() {
    let setup = Setup::new().await;
    let results = setup
        .apply(vec![
            merge("user", 0, "Anonymous", MergeKind::Force),
            merge("null", 1, "user", MergeKind::Force),
            merge("user", 2, " ", MergeKind::Safe),
        ])
        .await;
    for result in &results {
        assert_eq!(result.refused, Some(MergeRefusal::IllegalId));
        assert_eq!(result.mode, PersonMode::Full);
    }
    for id in ["user", "null"] {
        let person = setup.store.person(setup.team(), id).await.unwrap().unwrap();
        assert_eq!(person.uuid, person_uuid(setup.team(), id));
        assert!(!person.is_identified, "{id}");
    }
    assert_eq!(setup.now("Anonymous").await, None);
    setup.finish().await;
}

#[tokio::test]
async fn a_refused_merge_still_identifies_the_target() {
    let setup = Setup::new().await;
    let mut alias = merge("b", 2, "a", MergeKind::Safe);
    alias.identify = false;
    let mut known = change("a", 0, json!({}));
    known.identify = true;
    let results = setup
        .apply(vec![known, change("b", 1, json!({})), alias])
        .await;
    assert_eq!(results[2].refused, Some(MergeRefusal::SourceIdentified));
    let person = setup
        .store
        .person(setup.team(), "b")
        .await
        .unwrap()
        .unwrap();
    assert!(person.is_identified);
    setup.finish().await;
}

#[tokio::test]
async fn events_without_processing_for_a_known_person() {
    let setup = Setup::new().await;
    let team = setup.team();
    let mut wants = personless("p", 100);
    wants.set = object(json!({"x": 1}));
    let changes = vec![
        personless("p", 0),
        change("p", 0, json!({"a": 1})),
        personless("p", 60),
        wants,
    ];
    let results = setup.apply(changes).await;
    let modes: Vec<_> = results.iter().map(|result| result.mode).collect();
    let (none, full) = (PersonMode::Propertyless, PersonMode::Full);
    assert_eq!(modes, [none, full, none, PersonMode::ForceUpgrade]);
    assert!(
        results
            .iter()
            .all(|result| result.person_id == person_uuid(team, "p"))
    );
    assert!(results[3].properties.is_empty());
    assert_eq!(results[0].created_at.timestamp(), 5, "there was no person");
    assert_eq!(results[3].created_at, at(0));
    assert_eq!(
        setup.now("p").await.unwrap().1,
        json!({"a": 1}),
        "nothing changes"
    );

    setup
        .execute("UPDATE teams SET person_processing_opt_out = true WHERE id = $1")
        .await;
    let results = setup.apply(vec![personless("p", 100)]).await;
    assert_eq!(results[0].mode, none);
    setup.finish().await;
}

#[tokio::test]
async fn an_id_without_a_person_gets_an_override_when_it_is_identified() {
    let setup = Setup::new().await;
    let team = setup.team();
    let first = setup.apply(vec![personless("anon", 0)]).await;
    assert_eq!(first[0].person_id, person_uuid(team, "anon"));
    assert_eq!(setup.outbox().await, [], "nothing is written for it");
    setup
        .apply(vec![merge("user", 1, "anon", MergeKind::Safe)])
        .await;
    let overrides = setup.latest("override", "distinct_id").await;
    assert_eq!(overrides.len(), 1, "user has its own uuid already");
    assert_eq!(
        overrides["anon"]["person_id"],
        json!(person_uuid(team, "user"))
    );
    setup.finish().await;
}

#[tokio::test]
async fn changes_that_posthog_skips_are_not_written() {
    let setup = Setup::new().await;
    let first = json!({"$browser": "Firefox", "plan": "free"});
    setup.apply(vec![change("p", 0, first)]).await;
    let written = setup.outbox().await.len();

    let url = json!({"$browser": "Safari"});
    let results = setup
        .apply(vec![change("p", 1, url), change("p", 2, json!({}))])
        .await;
    assert_eq!(
        results[1].properties["$browser"], "Safari",
        "the events have it"
    );
    assert!(Arc::ptr_eq(&results[0].properties, &results[1].properties));
    assert_eq!(setup.outbox().await.len(), written);
    assert_eq!(setup.now("p").await.unwrap().1["$browser"], "Firefox");
    let mut once = change("p", 3, json!({}));
    once.set_once = object(json!({"$os": "Linux"}));
    setup.apply(vec![once]).await;
    assert_eq!(setup.outbox().await.len(), written);

    // Anything else takes it along, and an identify event is always written.
    let both = json!({"$browser": "Chrome", "plan": "pro"});
    setup.apply(vec![change("p", 4, both.clone())]).await;
    assert_eq!(setup.now("p").await.unwrap().1, both);
    let mut identify = change("p", 5, json!({"$browser": "Edge"}));
    identify.identify = true;
    setup.apply(vec![identify]).await;
    assert_eq!(setup.now("p").await.unwrap().1["$browser"], "Edge");
    // A new key counts, even a volatile one.
    setup
        .apply(vec![change("p", 6, json!({"$os": "Linux"}))])
        .await;
    assert_eq!(setup.now("p").await.unwrap().1["$os"], "Linux");
    setup.finish().await;
}

#[tokio::test]
async fn one_write_per_person_and_batch() {
    let setup = Setup::new().await;
    let changes = (0..500).map(|n| change("hot", n, json!({"n": n})));
    let results = setup.apply(changes.collect()).await;
    for (n, result) in results.iter().enumerate() {
        assert_eq!(result.properties["n"], n);
    }
    assert_eq!(setup.outbox().await.len(), 1);
    let quiet = (0..500).map(|n| change("hot", n, json!({})));
    let results = setup.apply(quiet.collect()).await;
    let first = &results[0].properties;
    assert!(
        results
            .iter()
            .all(|result| Arc::ptr_eq(first, &result.properties))
    );
    assert_eq!(setup.outbox().await.len(), 1);
    setup.finish().await;
}

#[tokio::test]
async fn copies_of_properties_are_limited() {
    let setup = Setup::new().await;
    // 200 different copies of 500 KB would be 100 MB.
    let big = "x".repeat(500_000);
    let mut changes = vec![change("p", 0, json!({"big": big}))];
    changes.extend((1..=200).map(|n| change("p", n, json!({"n": n}))));
    let batch = "big";
    let results = setup
        .store
        .apply(setup.team(), batch, changes.clone())
        .await
        .unwrap();
    let mut different: Vec<_> = results.iter().map(|r| Arc::as_ptr(&r.properties)).collect();
    different.dedup();
    assert!((100..150).contains(&different.len()), "{}", different.len());
    assert_eq!(
        setup.now("p").await.unwrap().1["n"],
        200,
        "the person has the last"
    );
    let size = setup
        .number("SELECT length(results)::bigint FROM person_batches WHERE team_id = $1")
        .await;
    assert!(size < 100_000, "{size}");
    let again = setup
        .store
        .apply(setup.team(), batch, changes)
        .await
        .unwrap();
    assert_eq!(again, results);
    setup.finish().await;
}

#[tokio::test]
async fn merges_move_flag_overrides_and_cohort_members() {
    let setup = Setup::new().await;
    let team = setup.team();
    let ids = ["target", "one", "two"];
    let changes = ids.iter().map(|id| change(id, 0, json!({}))).collect();
    setup.apply(changes).await;
    setup
        .execute(
            "INSERT INTO flag_hash_key_overrides
             SELECT $1, person_id, flag, distinct_id || '-hash' FROM person_distinct_ids,
                 (VALUES ('target', 'both'), ('one', 'both'), ('one', 'sources'),
                     ('two', 'sources'), ('two', 'two')) AS rows (id, flag)
             WHERE distinct_id = id AND team_id = $1",
        )
        .await;
    for id in 1..=2_i64 {
        sqlx::query(
            "INSERT INTO cohorts (id, project_id, name, is_static)
             VALUES ($1, (SELECT project_id FROM teams WHERE id = $2), '', true)",
        )
        .bind(id)
        .bind(team)
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    }
    for (cohort, id) in [(1_i64, "target"), (1, "one"), (2, "one"), (2, "two")] {
        sqlx::query("INSERT INTO static_cohort_members VALUES ($1, $2, $3)")
            .bind(cohort)
            .bind(team)
            .bind(person_uuid(team, id))
            .execute(&setup.context.postgres)
            .await
            .unwrap();
    }
    // `one` comes first, and `two` through a chain of merges.
    let merges = vec![
        merge("target", 1, "one", MergeKind::Safe),
        merge("new", 2, "two", MergeKind::Safe),
        merge("target", 3, "new", MergeKind::Force),
    ];
    setup.apply(merges).await;
    let flags: Vec<(String, String)> = sqlx::query_as(
        "SELECT flag_key, hash_key FROM flag_hash_key_overrides JOIN person_distinct_ids
             USING (team_id, person_id) WHERE distinct_id = 'target' ORDER BY flag_key",
    )
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    let flag = |flag: &str, hash: &str| (flag.to_owned(), hash.to_owned());
    let expected = [
        flag("both", "target-hash"),
        flag("sources", "one-hash"),
        flag("two", "two-hash"),
    ];
    assert_eq!(flags, expected);
    let members: Vec<(i64, Uuid)> =
        sqlx::query_as("SELECT cohort_id, person_uuid FROM static_cohort_members ORDER BY 1")
            .fetch_all(&setup.context.postgres)
            .await
            .unwrap();
    let target = person_uuid(team, "target");
    assert_eq!(members, [(1, target), (2, target)]);
    setup.finish().await;
}

#[tokio::test]
async fn a_transaction_has_one_version_for_all_its_rows() {
    let setup = Setup::new().await;
    let start = chrono::Utc::now().timestamp_micros();
    let versions = async || {
        let rows = setup.outbox().await.into_iter();
        let versions = rows.map(|(_, row)| row["version"].as_i64().unwrap());
        versions.collect::<std::collections::BTreeSet<_>>()
    };
    let many = vec![change("p", 0, json!({})), change("q", 0, json!({}))];
    setup.apply(many).await;
    setup.apply(vec![merge("p", 1, "q", MergeKind::Safe)]).await;
    let found = Vec::from_iter(versions().await);
    assert_eq!(found.len(), 2);
    assert!(
        found[0] >= start && found[1] < start + 60_000_000,
        "times in microseconds"
    );
    setup.clock_goes_back().await;
    setup.apply(vec![change("r", 0, json!({}))]).await;
    assert_eq!(versions().await.last(), Some(&9_000_000_000_100_001));
    // Copied rows cannot use up the versions.
    let mut huge = copy(Uuid::from_u128(1), 0, &[("huge", i64::MAX)], json!({}));
    huge.version = i64::MAX;
    setup.store.import(setup.team(), vec![huge]).await.unwrap();
    setup.apply(vec![change("huge", 0, json!({"a": 1}))]).await;
    assert_eq!(versions().await.last(), Some(&9_000_000_000_100_003));
    setup.finish().await;
}

/// The event `$set` is always saved.
#[tokio::test]
async fn a_forced_change_is_written() {
    let setup = Setup::new().await;
    setup
        .apply(vec![change("p", 0, json!({"$browser": "Firefox"}))])
        .await;
    let mut set = change("p", 1, json!({"$browser": "Safari"}));
    set.force = true;
    setup.apply(vec![set]).await;
    assert_eq!(setup.now("p").await.unwrap().1["$browser"], "Safari");
    setup.finish().await;
}

#[tokio::test]
async fn a_person_that_returns_after_a_deletion() {
    let setup = Setup::new().await;
    let team = setup.team();
    let changes = vec![
        merge("user", 0, "anon", MergeKind::Safe),
        change("anon", 1, json!({"mail": "x"})),
    ];
    setup.apply(changes).await;
    let user = person_uuid(team, "user");
    let keys = Selection::DistinctIds(vec!["anon".into(), "unknown".into()]);
    let deleted = edit::delete(&setup.context, &setup.access(team), keys, Also::default())
        .await
        .unwrap();
    assert_eq!(deleted, 1);
    assert_eq!(
        setup.jobs.0.lock().unwrap().len(),
        0,
        "events were not to be deleted"
    );
    let overrides = setup.latest("override", "distinct_id").await;
    assert_eq!(overrides["anon"]["is_deleted"], 1);
    let gone = setup.latest("person", "id").await[&user.to_string()].clone();
    assert_eq!(
        (&gone["is_deleted"], &gone["properties"]),
        (&json!(1), &json!("{}"))
    );

    let results = setup.apply(vec![change("anon", 9, json!({"b": 1}))]).await;
    assert_eq!(results[0].person_id, person_uuid(team, "anon"));
    assert_eq!(plain(&results[0].properties), json!({"b": 1}));
    assert_eq!(results[0].created_at, at(9));
    setup.apply(vec![change("user", 9, json!({"c": 1}))]).await;
    let persons = setup.latest("person", "id").await;
    assert_eq!(
        persons[&user.to_string()]["is_deleted"],
        0,
        "a higher version"
    );
    let overrides = setup.latest("override", "distinct_id").await;
    assert_eq!(
        overrides["anon"]["is_deleted"], 1,
        "the old one stays hidden"
    );
    setup.finish().await;
}

fn copy(uuid: Uuid, second: i64, ids: &[(&str, i64)], properties: Value) -> ImportedPerson {
    ImportedPerson {
        uuid,
        created_at: at(second),
        is_identified: false,
        version: 4,
        properties: object(properties),
        distinct_ids: ids
            .iter()
            .map(|(id, version)| ((*id).into(), *version))
            .collect(),
    }
}

#[tokio::test]
async fn deleted_persons_are_not_imported() {
    let setup = Setup::new().await;
    let team = setup.team();
    let (old, main) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let persons = vec![
        copy(old, 0, &[("old", 0)], json!({"mail": "a"})),
        copy(main, 0, &[("main", 0)], json!({"mail": "b"})),
    ];
    setup.store.import(team, persons.clone()).await.unwrap();
    setup
        .apply(vec![merge("main", 1, "old", MergeKind::Safe)])
        .await;
    let main_id = Selection::DistinctIds(vec!["main".into()]);
    edit::delete(&setup.context, &setup.access(team), main_id, EVENTS)
        .await
        .unwrap();
    // It came back here as well. The deleted properties must not.
    setup.apply(vec![change("main", 5, json!({"c": 1}))]).await;
    let report = setup.store.import(team, persons).await.unwrap();
    assert_eq!((report.skipped, report.created, report.updated), (2, 0, 0));
    assert_eq!(setup.now("main").await.unwrap().1, json!({"c": 1}));
    assert_eq!(
        setup.now("old").await,
        None,
        "nor the one that was merged into it"
    );

    // The same uuid made again after the deletion is another life.
    let later = chrono::Utc::now().timestamp() - at(0).timestamp() + 100;
    let returned = copy(main, later, &[("later", 0)], json!({"new": 1}));
    let report = setup.store.import(team, vec![returned]).await.unwrap();
    assert_eq!(report.created, 1);
    let row = setup.latest("person", "id").await[&main.to_string()].clone();
    assert_eq!(row["is_deleted"], 0, "ClickHouse sees it");
    setup.finish().await;
}

/// Found by the random test.
#[tokio::test]
async fn an_id_of_a_deleted_person_that_is_imported_with_another_one() {
    let setup = Setup::new().await;
    setup.apply(vec![change("c", 0, json!({}))]).await;
    let ids = Selection::DistinctIds(vec!["c".into()]);
    edit::delete(
        &setup.context,
        &setup.access(setup.team()),
        ids,
        Also::default(),
    )
    .await
    .unwrap();
    setup.apply(vec![personless("c", 1)]).await;
    // Made there after the deletion here, or it would be the deleted one.
    let mut person = copy(Uuid::from_u128(9), 0, &[("c", 0)], json!({}));
    person.created_at = chrono::Utc::now() + chrono::TimeDelta::hours(1);
    setup
        .store
        .import(setup.team(), vec![person])
        .await
        .unwrap();
    // The deleted override has the time of the deletion as its version.
    let row = &setup.latest("override", "distinct_id").await["c"];
    assert_eq!(row["is_deleted"], 0);
    assert_eq!(row["person_id"], json!(Uuid::from_u128(9)));
    setup.finish().await;
}

#[tokio::test]
async fn imported_versions_continue() {
    let setup = Setup::new().await;
    let team = setup.team();
    let uuid = Uuid::from_u128(5);
    let person = |version| copy(uuid, 0, &[("a", 0), ("b", version)], json!({}));
    setup.store.import(team, vec![person(3)]).await.unwrap();
    let rows = setup.outbox().await;
    assert_eq!(
        rows.len(),
        1,
        "there are no events here that need an override"
    );
    assert_eq!(rows[0].1["version"], 4);
    // Repeating it writes nothing.
    setup.store.import(team, vec![person(3)]).await.unwrap();
    assert_eq!(setup.outbox().await.len(), 1);
    setup.store.import(team, vec![person(7)]).await.unwrap();
    let version = "SELECT version FROM person_distinct_ids WHERE team_id = $1
                   AND distinct_id = 'b'";
    assert_eq!(setup.number(version).await, 7);
    setup.store.import(team, vec![person(2)]).await.unwrap();
    assert_eq!(setup.number(version).await, 7);

    // Events without a person arrived before their person was copied.
    setup.apply(vec![personless("late", 0)]).await;
    let late = copy(Uuid::from_u128(6), 0, &[("late", 1)], json!({}));
    setup.store.import(team, vec![late]).await.unwrap();
    let overrides = setup.latest("override", "distinct_id").await;
    assert_eq!(overrides["late"]["person_id"], json!(Uuid::from_u128(6)));
    assert_eq!(overrides["late"]["version"], 1);
    setup.finish().await;
}

#[tokio::test]
async fn a_copied_person_is_found_by_the_uuid_of_its_first_id() {
    let setup = Setup::new().await;
    let team = setup.team();
    let uuid = person_uuid(team, "first");
    let person = copy(uuid, 0, &[("second", 0)], json!({"a": 1}));
    setup.store.import(team, vec![person]).await.unwrap();
    let results = setup.apply(vec![change("first", 1, json!({"b": 1}))]).await;
    assert_eq!(results[0].person_id, uuid);
    let expected = Some((uuid, json!({"a": 1, "b": 1})));
    assert_eq!(setup.now("first").await, expected);
    assert_eq!(setup.now("second").await, expected);
    setup.finish().await;
}

#[tokio::test]
async fn sizes_at_the_limit() {
    let setup = Setup::new().await;
    let big = |n: usize| "x".repeat(n);
    let mut second = change("p", 1, json!({"a": big(400_000)}));
    second.unset = vec!["b".into()];
    let changes = vec![
        change("p", 0, json!({"a": 1, "b": big(400_000)})),
        // Too large only without the `unset`.
        second,
        change("p", 2, json!({"c": big(400_000)})),
        change("q", 3, json!({"d": big(400_000), "email": "q@example.com"})),
        merge("p", 4, "q", MergeKind::Safe),
        change("new", 5, json!({"a": big(MAX_PROPERTIES_BYTES)})),
    ];
    let results = setup.apply(changes).await;
    let too_large: Vec<_> = results.iter().map(|result| result.too_large).collect();
    assert_eq!(too_large, [false, false, true, false, false, true]);
    let keys: Vec<_> = results[4].properties.keys().map(String::as_str).collect();
    // The merge is done, and only what does not fit is left out.
    assert_eq!(keys, ["$creator_event_uuid", "a", "email"]);
    let new: Vec<_> = results[5].properties.keys().collect();
    assert_eq!(new, ["$creator_event_uuid"]);
    setup.finish().await;
}

#[tokio::test]
async fn numbers_and_depth_that_jsonb_refuses() {
    let setup = Setup::new().await;
    let mut deep = json!(1);
    for _ in 0..500 {
        deep = json!([deep]);
    }
    let set = json!({"huge": 1.7e308, "tiny": 5e-324, "whole": 1e18, "deep": deep, "x": 1});
    let results = setup.apply(vec![change("p", 0, set)]).await;
    let (_, stored) = setup.now("p").await.unwrap();
    assert_eq!(
        stored,
        plain(&results[0].properties),
        "the event has what is stored"
    );
    assert_eq!(
        (&stored["x"], &stored["whole"]),
        (&json!(1), &json!(10_i64.pow(18)))
    );
    let again = setup.apply(vec![change("p", 1, stored)]).await;
    assert_eq!(again[0].properties, results[0].properties);
    assert_eq!(
        setup.outbox().await.len(),
        1,
        "the same values are no change"
    );
    setup.finish().await;
}

#[tokio::test]
async fn groups_are_written_once_and_only_if_they_change() {
    let setup = Setup::new().await;
    let group = |key: &str, set: Value| GroupChange {
        unread: None,
        type_index: 1,
        key: key.into(),
        set: object(set),
        timestamp: at(0),
    };
    let changes = vec![
        group("b", json!({"x": 1, "y": {"z": [1]}})),
        group("a", json!({})),
        group("b", json!({"x": 2})),
    ];
    for _ in 0..2 {
        setup
            .store
            .apply_groups(setup.team(), changes.clone())
            .await
            .unwrap();
        // The second time `x` changes to 1 and back to 2.
    }
    let rows = setup.latest("group", "group_key").await;
    assert_eq!(rows["b"]["properties"], r#"{"x":2,"y":{"z":[1]}}"#);
    assert_eq!(rows["a"]["properties"], "{}");
    let before = setup.outbox().await.len();
    let same = vec![group("b", json!({"x": 2, "y": {"z": [1]}}))];
    setup.store.apply_groups(setup.team(), same).await.unwrap();
    assert_eq!(setup.outbox().await.len(), before);
    setup.finish().await;
}

/// A batch can be full of small values that take a hundred times the memory of their text.
#[tokio::test]
async fn persons_with_large_changes_are_saved_in_parts() {
    let setup = Setup::new().await;
    // 60 KB of text and 7 MB in memory: less than a person can have.
    let small = |n: usize| json!({"n": n, "list": vec![json!({"": 0}); 8_000]});
    let large = |id: String, n: usize| unread(change(&id, 1, small(n)));
    let changes: Vec<_> = (0..40).map(|n| large(format!("p{n}"), n)).collect();
    let before = setup.steps_of(&changes[..1]).await;
    let steps = setup.steps_of(&changes).await;
    assert!(steps > 2 * before, "{steps} and {before} round trips");
    for n in [0, 39] {
        let (_, now) = setup.now(&format!("p{n}")).await.unwrap();
        assert_eq!((&now["n"], &now["list"]), (&json!(n), &small(n)["list"]));
    }
    // More than a person can have, though the text is short enough. The rest of the event counts.
    let list = vec![json!({"": 0}); 30_000];
    let mut last = unread(change("p1", 2, json!({"n": 0, "more": list})));
    last.identify = true;
    let results = setup.apply(vec![last]).await;
    assert!(results[0].too_large);
    assert_eq!(setup.now("p1").await.unwrap().1["n"], 1);
    setup.finish().await;
}

/// After the process ended again and again with a batch.
#[tokio::test]
async fn careful_calls_change_the_same_with_less_in_memory() {
    let setup = Setup::new().await;
    add_large_persons(&setup, 40).await;
    let changes = |n: i32| -> Vec<_> {
        let ids = (1..=40).map(|id| format!("p{id}"));
        ids.map(|id| change(&id, n.into(), json!({"n": n})))
            .collect()
    };
    let mut steps = vec![];
    for (n, mut room) in [(1, Room::default()), (2, Room::careful())] {
        let (store, taken) = setup.store.counting();
        let (token, changes) = (n.to_string(), changes(n));
        let results = store.apply_within(setup.team(), &token, changes.clone(), &mut room);
        let results = results.await.unwrap();
        steps.push(taken.load(std::sync::atomic::Ordering::SeqCst));
        let shown = |result: &&PersonResult| result.properties.contains_key("text");
        let shown = results.iter().filter(shown).count();
        let expected = if room.is_careful { 10..20 } else { 40..41 };
        assert!(expected.contains(&shown), "{shown}");
        for id in ["p1", "p40"] {
            assert_eq!(setup.now(id).await.unwrap().1["n"], n);
        }
        // A repeat shows what it showed the first time, whatever the room is now.
        let mut room = Room::careful();
        let again = store.apply_within(setup.team(), &token, changes, &mut room);
        assert_eq!(again.await.unwrap(), results);
    }
    assert!(steps[1] > 2 * steps[0], "{steps:?}");
    setup.finish().await;
}

/// Nobody reads it, but its merge counts, and so do the changes around it.
#[tokio::test]
async fn a_change_that_is_too_large_to_be_read_still_merges() {
    let setup = Setup::new().await;
    let mut large = merge("user", 2, "anon", MergeKind::Safe);
    large.unread = Some(Unread::TooLarge);
    let changes = vec![
        change("anon", 1, json!({"a": 1})),
        large,
        change("anon", 3, json!({"b": 2})),
    ];
    let results = setup.apply(changes).await;
    let too_large: Vec<_> = results.iter().map(|result| result.too_large).collect();
    assert_eq!(too_large, [false, true, false]);
    assert_eq!(results[0].person_id, results[1].person_id);
    assert_eq!(results[1].properties["a"], 1);
    let (_, now) = setup.now("user").await.unwrap();
    assert_eq!((&now["a"], &now["b"]), (&json!(1), &json!(2)));
    setup.finish().await;
}
