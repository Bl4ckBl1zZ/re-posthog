use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ids::TeamId;
use crate::persons::{
    GroupChange, ImportReport, ImportedPerson, MAX_ID_CHARS, MAX_PROPERTIES_BYTES, Merge,
    MergeKind, MergeRefusal, PersonChange, PersonMode, PersonStore, person_uuid,
};
use crate::teams::Team;

/// Checks what every [`PersonStore`] must do. `teams` are at least two teams of
/// different projects, without persons, groups or group types.
///
/// A store in Postgres also needs its own tests for what this cannot see:
/// concurrent merges, a crash in the middle, versions, the outbox, flag overrides
/// and cohort members that move, returning persons, illegal ids, and events
/// without processing for a known person, imports of deleted persons, and the size of
/// stored results.
///
/// # Panics
/// Panics if the store breaks the contract.
pub async fn check_person_store_contract(store: &dyn PersonStore, teams: &[Team]) {
    let (team, other) = (teams[0].id, teams[1].id);
    properties(store, team).await;
    merges(store, team, other).await;
    a_batch_counts_once(store, team, other).await;
    limits(store, team).await;
    any_text(store, team).await;
    imports(store, team).await;
    groups(store, &teams[0], &teams[1]).await;
}

fn at(second: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_750_000_000 + second, 0).unwrap()
}

fn change(distinct_id: &str, second: i64, set: Value) -> PersonChange {
    PersonChange {
        distinct_id: distinct_id.into(),
        event_uuid: Uuid::now_v7(),
        timestamp: at(second),
        process: true,
        merge: None,
        identify: false,
        force: false,
        set: object(set),
        set_once: object(json!({})),
        unset: vec![],
        unread: None,
    }
}

fn identify(distinct_id: &str, second: i64, source: &str, kind: MergeKind) -> PersonChange {
    PersonChange {
        merge: Some(Merge {
            source: source.into(),
            kind,
        }),
        identify: true,
        ..change(distinct_id, second, json!({}))
    }
}

fn object(value: Value) -> crate::persons::Properties {
    value.as_object().unwrap().clone()
}

/// Without `$creator_event_uuid`.
fn plain(properties: &crate::persons::Properties) -> Value {
    let mut properties = properties.clone();
    properties.remove("$creator_event_uuid");
    properties.into()
}

/// The person's uuid and properties now.
async fn now(store: &dyn PersonStore, team: TeamId, distinct_id: &str) -> (Uuid, Value) {
    let person = store.person(team, distinct_id).await.unwrap().unwrap();
    (person.uuid, plain(&person.properties))
}

fn changes_creator(changes: &[PersonChange]) -> Value {
    changes[0].event_uuid.to_string().into()
}

async fn properties(store: &dyn PersonStore, team: TeamId) {
    let mut second = change("p", 1, json!({"a": 2, "new": 1}));
    second.set_once = object(json!({"a": 9, "once": 1, "new": 9}));
    second.unset = vec!["b".into(), "new".into(), "missing".into()];
    let personless = PersonChange {
        process: false,
        ..change("nobody", 0, json!({"a": 1}))
    };
    let changes = vec![change("p", 0, json!({"a": 1, "b": 1})), second, personless];
    let creator = changes_creator(&changes);
    let results = store.apply(team, "properties", changes).await.unwrap();
    let created = results[1].properties.get("$creator_event_uuid");
    assert_eq!(created, Some(&creator), "the event that made the person");

    assert_eq!(results.len(), 3);
    assert_eq!(plain(&results[0].properties), json!({"a": 1, "b": 1}));
    let end = json!({"a": 2, "new": 1, "once": 1});
    assert_eq!(
        plain(&results[1].properties),
        end,
        "`new` was not there before"
    );
    assert_eq!(results[1].person_id, person_uuid(team, "p"));
    assert_eq!(results[1].created_at, at(0));
    assert_eq!(results[1].mode, PersonMode::Full);
    assert_eq!(now(store, team, "p").await, (person_uuid(team, "p"), end));

    assert_eq!(results[2].mode, PersonMode::Propertyless);
    assert_eq!(results[2].person_id, person_uuid(team, "nobody"));
    assert!(results[2].properties.is_empty());
    assert_eq!(store.person(team, "nobody").await.unwrap(), None);
}

async fn merges(store: &dyn PersonStore, team: TeamId, other: TeamId) {
    let changes = vec![
        change("anon", 10, json!({"a": 1, "b": 1})),
        change("user", 11, json!({"b": 2})),
        identify("user", 12, "anon", MergeKind::Safe),
        identify("another", 13, "user", MergeKind::Safe),
        change("third", 14, json!({})),
        identify("third", 15, "user", MergeKind::Safe),
        identify("third", 16, "user", MergeKind::Force),
        identify("fresh", 17, "unseen", MergeKind::Safe),
        identify("itself", 18, "itself", MergeKind::Safe),
        change("known", 19, json!({"k": 1})),
        identify("joins", 20, "known", MergeKind::Safe),
        identify("forced", 21, "known", MergeKind::Force),
    ];
    let results = store.apply(team, "merges", changes).await.unwrap();
    let user = person_uuid(team, "user");
    assert_eq!(results[2].person_id, user);
    assert_eq!(plain(&results[2].properties), json!({"a": 1, "b": 2}));
    assert_eq!(results[2].created_at, at(10), "the earlier one");
    // Or a new user of a shared device would get the account of the one before.
    let another = person_uuid(team, "another");
    assert_eq!(results[3].refused, Some(MergeRefusal::SourceIdentified));
    assert_eq!(results[3].person_id, another, "a person of its own");
    assert_eq!(results[3].created_at, at(13));
    assert_eq!(plain(&results[3].properties), json!({}));
    let joined = (person_uuid(team, "known"), json!({"k": 1}));
    for id in ["joins", "forced"] {
        assert_eq!(
            now(store, team, id).await,
            joined,
            "{id} joins the known person"
        );
    }
    assert_eq!(results[5].refused, Some(MergeRefusal::SourceIdentified));
    assert_eq!(results[5].person_id, person_uuid(team, "third"));
    let untouched = plain(&results[5].properties);
    assert_eq!(untouched, json!({}), "a refused merge moves nothing");
    assert_eq!((results[6].refused, results[8].refused), (None, None));
    for id in ["anon", "user", "third"] {
        let person = store.person(team, id).await.unwrap().unwrap();
        assert_eq!(person.uuid, person_uuid(team, "third"), "{id}");
        assert!(person.is_identified);
    }
    let person = store.person(team, "another").await.unwrap().unwrap();
    assert_eq!((person.uuid, person.is_identified), (another, true));
    let fresh = now(store, team, "fresh").await;
    assert_eq!(fresh, now(store, team, "unseen").await);
    let itself = store.person(team, "itself").await.unwrap().unwrap();
    assert!(itself.is_identified, "without a merge too");
    assert_eq!(store.person(other, "anon").await.unwrap(), None);
}

async fn a_batch_counts_once(store: &dyn PersonStore, team: TeamId, other: TeamId) {
    let before = vec![change("r-user", 20, json!({"plan": "pro"}))];
    store.apply(team, "replay 1", before).await.unwrap();
    // Without the stored results, a second run would set `free` on the user,
    // because by then the anonymous id belongs to them.
    let batch = vec![
        change("r-anon", 21, json!({"plan": "free"})),
        identify("r-user", 22, "r-anon", MergeKind::Safe),
    ];
    let first = store.apply(team, "replay 2", batch.clone()).await.unwrap();
    // The same log batch also has events of another team.
    let theirs = vec![change("r-other", 21, json!({"x": 1}))];
    let theirs = store.apply(other, "replay 2", theirs).await.unwrap();
    assert_eq!(theirs.len(), 1);
    assert_eq!(theirs[0].person_id, person_uuid(other, "r-other"));
    let again = store.apply(team, "replay 2", batch.clone()).await;
    assert_eq!(first, again.unwrap());
    // After a setting changed, the first event is missing and another one is there.
    let differs = vec![change("r-new", 22, json!({"x": 1})), batch[1].clone()];
    let differs = store.apply(team, "replay 2", differs).await.unwrap();
    assert_eq!(differs.len(), 2);
    assert_eq!(differs[0].person_id, person_uuid(team, "r-new"));
    assert_eq!(differs[1], first[1], "matched by its uuid");
    assert_eq!(store.person(team, "r-new").await.unwrap(), None);
    let user = (person_uuid(team, "r-user"), json!({"plan": "pro"}));
    assert_eq!(now(store, team, "r-user").await, user);
    let next = vec![change("r-user", 23, json!({"plan": "max"}))];
    let next = store.apply(team, "replay 3", next).await.unwrap();
    assert_eq!(plain(&next[0].properties), json!({"plan": "max"}));
}

async fn limits(store: &dyn PersonStore, team: TeamId) {
    let long = "é".repeat(MAX_ID_CHARS + 1);
    let fits = "é".repeat(MAX_ID_CHARS);
    let mut large = change("l-user", 26, json!({"x": "x".repeat(MAX_PROPERTIES_BYTES)}));
    large.set.insert("y".into(), 1.into());
    let changes = vec![
        change("l-user", 25, json!({"y": 0})),
        large,
        identify("l-user", 27, &long, MergeKind::Force),
        identify("l-user", 28, &fits, MergeKind::Safe),
    ];
    let results = store.apply(team, "limits", changes).await.unwrap();
    let too_large: Vec<_> = results.iter().map(|result| result.too_large).collect();
    assert_eq!(too_large, [false, true, false, false]);
    assert_eq!(results[2].refused, Some(MergeRefusal::IllegalId));
    assert_eq!(store.person(team, &long).await.unwrap(), None);
    let user = (person_uuid(team, "l-user"), json!({"y": 0}));
    assert_eq!(now(store, team, &fits).await, user);
    // Postgres stores no time after the year 294276.
    let mut far = change("l-far", 0, json!({}));
    far.timestamp = DateTime::<Utc>::MAX_UTC;
    let mut early = change("l-early", 0, json!({}));
    early.timestamp = DateTime::<Utc>::MIN_UTC;
    let far = store.apply(team, "times", vec![far, early]).await.unwrap();
    assert_eq!(far.len(), 2);
}

async fn any_text(store: &dyn PersonStore, team: TeamId) {
    let mut awkward = change(
        "nul\0id",
        30,
        json!({"k\0": ["v\0", {"n\0": "\0"}], "gone\0": 1}),
    );
    awkward.set_once = object(json!({"o\0": "\0"}));
    let mut second = identify("nul\0id", 31, "nul\0source", MergeKind::Safe);
    second.unset = vec!["gone\0".into()];
    let changes = vec![awkward, second];
    store.apply(team, "text", changes).await.unwrap();
    let expected =
        json!({"k\u{fffd}": ["v\u{fffd}", {"n\u{fffd}": "\u{fffd}"}], "o\u{fffd}": "\u{fffd}"});
    let person = now(store, team, "nul\u{fffd}id").await;
    assert_eq!(person, (person_uuid(team, "nul\u{fffd}id"), expected));
    assert_eq!(now(store, team, "nul\u{fffd}source").await, person);
    assert_eq!(
        now(store, team, "nul\0id").await,
        person,
        "also when reading"
    );
}

async fn imports(store: &dyn PersonStore, team: TeamId) {
    let live = vec![
        change("i-1", 100, json!({"plan": "new", "$initial_url": "/late"})),
        change("i-2", 101, json!({"city": "Bonn"})),
    ];
    store.apply(team, "import", live).await.unwrap();
    let old = person_uuid(team, "i-0");
    let import = |uuid, ids: &[&str], properties| ImportedPerson {
        uuid,
        created_at: at(50),
        is_identified: true,
        version: 3,
        properties: object(properties),
        distinct_ids: ids.iter().map(|id| ((*id).into(), 2)).collect(),
    };
    let properties = json!({"plan": "old", "x\0": 1, "$initial_url": "/first"});
    let batch = vec![
        // The same person as here.
        import(person_uuid(team, "i-1"), &["i-1", "i-1b"], properties),
        // i-2 was made here before its real person was copied.
        import(old, &["i-0", "i-2"], json!({"city": "Kiel", "a": 1})),
        import(Uuid::from_u128(7), &["i-3"], json!({})),
    ];
    let report = store.import(team, batch.clone()).await.unwrap();
    let expected = ImportReport {
        created: 2,
        updated: 1,
        merged: 1,
        skipped: 0,
    };
    assert_eq!(report, expected);
    for repeat in 0..2 {
        let first = json!({"plan": "new", "x\u{fffd}": 1, "$initial_url": "/first"});
        let first = (person_uuid(team, "i-1"), first);
        assert_eq!(now(store, team, "i-1b").await, first, "repeat {repeat}");
        let merged = (old, json!({"city": "Bonn", "a": 1}));
        assert_eq!(now(store, team, "i-2").await, merged, "repeat {repeat}");
        assert_eq!(now(store, team, "i-0").await, merged);
        assert_eq!(now(store, team, "i-3").await.0, Uuid::from_u128(7));
        let person = store.person(team, "i-1").await.unwrap().unwrap();
        assert_eq!((person.created_at, person.is_identified), (at(50), true));
        let report = store.import(team, batch.clone()).await.unwrap();
        assert_eq!((report.created, report.merged), (0, 0));
    }
    // Merged here after the import. Importing again must not bring back the old
    // person or change the uuid of the known one.
    let (anon, user) = (Uuid::from_u128(10), Uuid::from_u128(11));
    let batch = vec![
        import(anon, &["m-anon"], json!({"a": 1})),
        import(user, &["m-user"], json!({"b": 1})),
    ];
    store.import(team, batch.clone()).await.unwrap();
    let merge = vec![
        identify("m-user", 150, "m-anon", MergeKind::Force),
        identify("m-last", 151, "m-new", MergeKind::Safe),
        identify("m-last", 152, "m-user", MergeKind::Force),
    ];
    store.apply(team, "import merge", merge).await.unwrap();
    let last = (person_uuid(team, "m-last"), json!({"a": 1, "b": 1}));
    for _ in 0..2 {
        for id in ["m-anon", "m-user", "m-last", "m-new"] {
            assert_eq!(now(store, team, id).await, last, "{id}");
        }
        let report = store.import(team, batch.clone()).await.unwrap();
        assert_eq!((report.created, report.merged), (0, 0));
    }
    let after = vec![change("i-9", 200, json!({}))];
    let after = store.apply(team, "after import", after).await.unwrap();
    assert_eq!(after[0].created_at - at(200), TimeDelta::zero());
}

async fn groups(store: &dyn PersonStore, team: &Team, other: &Team) {
    let (project, id) = (team.project_id, team.id);
    for (name, index) in [("org", 0), ("shop", 1), ("org", 0)] {
        let found = store.group_index(project, name).await.unwrap();
        assert_eq!(found, Some(index));
    }
    for name in ["c", "d", "e"] {
        store.group_index(project, name).await.unwrap();
    }
    assert_eq!(store.group_index(project, "f").await.unwrap(), None);
    assert_eq!(store.group_types(project).await.unwrap().len(), 5);
    assert_eq!(store.group_types(other.project_id).await.unwrap(), []);
    let long = "x".repeat(MAX_ID_CHARS + 1);
    let found = store.group_index(other.project_id, &long).await;
    assert_eq!(found.unwrap(), None, "too long, though there is room");
    let named = store.group_index(other.project_id, "o\0rg").await;
    assert_eq!(named.unwrap(), Some(0));
    let named = store.group_types(other.project_id).await.unwrap();
    assert_eq!(named, [("o\u{fffd}rg".into(), 0)]);

    let group = |set: Value| GroupChange {
        unread: None,
        type_index: 0,
        key: "a\0cme".into(),
        set: object(set),
        timestamp: at(0),
    };
    let mut unusable = group(json!({"x": 3}));
    unusable.key = long.clone();
    let changes = vec![
        group(json!({"x": 1, "y": "\0"})),
        unusable,
        group(json!({"z": "z".repeat(MAX_PROPERTIES_BYTES)})),
        group(json!({"x": 2})),
    ];
    for _ in 0..2 {
        store.apply_groups(id, changes.clone()).await.unwrap();
    }
    let found = store.group_properties(id, 0, "a\u{fffd}cme").await.unwrap();
    assert_eq!(json!(found), json!({"x": 2, "y": "\u{fffd}"}));
    let found = store.group_properties(id, 0, &long).await.unwrap();
    assert_eq!(found, None);
    let found = store.group_properties(other.id, 0, "a\u{fffd}cme").await;
    assert_eq!(found.unwrap(), None);
}
