//! Random calls against a model that does one change at a time, on plain maps.

use std::collections::{BTreeMap, HashMap, HashSet};

use app_core::ids::TeamId;
use app_core::persons::{
    ImportedPerson, Merge, MergeKind, MergeRefusal, PersonChange, PersonMode, PersonStore,
    Properties, person_uuid,
};
use app_core::testing::new_team;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestCaseError, TestRunner};
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{EVENTS, Setup, at, object, unread};
use crate::edit::{self, Key, Selection, Split};

#[derive(Debug, Clone, PartialEq)]
struct Person {
    created: i64,
    is_identified: bool,
    properties: Properties,
}

#[derive(Default, Clone)]
struct Model {
    persons: BTreeMap<Uuid, Person>,
    ids: BTreeMap<String, Uuid>,
    merged: HashMap<Uuid, Uuid>,
    deleted: Vec<Uuid>,
    deleted_ids: HashSet<String>,
    split_ids: HashSet<String>,
    /// Distinct id and person of each event so far whose person still exists.
    events: Vec<(String, Uuid)>,
}

#[derive(Debug, PartialEq)]
struct Expected {
    person: Uuid,
    created: i64,
    properties: Properties,
    mode: PersonMode,
    refused: Option<MergeRefusal>,
}

/// The creation of a person that does not exist, in PostHog.
const NEVER: i64 = 5 - 1_750_000_000;

/// What the first events have set. An import does not take it from the person who is merged.
fn is_first(key: &str) -> bool {
    key == "$creator_event_uuid" || key.starts_with("$initial_")
}

impl Model {
    fn find(&mut self, team: TeamId, id: &str) -> Option<Uuid> {
        if let Some(person) = self.ids.get(id) {
            return Some(*person);
        }
        let own = person_uuid(team, id);
        self.persons.contains_key(&own).then(|| {
            self.ids.insert(id.into(), own);
            own
        })
    }

    fn find_or_create(&mut self, team: TeamId, change: &PersonChange) -> Uuid {
        self.find(team, &change.distinct_id).unwrap_or_else(|| {
            let uuid = person_uuid(team, &change.distinct_id);
            let creator = json!({"$creator_event_uuid": change.event_uuid.to_string()});
            let person = Person {
                created: change.timestamp.timestamp() - at(0).timestamp(),
                is_identified: false,
                properties: object(creator),
            };
            self.persons.insert(uuid, person);
            self.merged.remove(&uuid);
            self.ids.insert(change.distinct_id.clone(), uuid);
            uuid
        })
    }

    fn merge(&mut self, source: Uuid, target: Uuid) {
        let old = self.persons.remove(&source).unwrap();
        let person = self.persons.get_mut(&target).unwrap();
        for (key, value) in old.properties {
            person.properties.entry(key).or_insert(value);
        }
        person.created = person.created.min(old.created);
        self.replace(source, target);
    }

    fn replace(&mut self, source: Uuid, target: Uuid) {
        for owner in self.ids.values_mut().chain(self.merged.values_mut()) {
            if *owner == source {
                *owner = target;
            }
        }
        self.merged.insert(source, target);
    }

    fn apply(&mut self, team: TeamId, change: &PersonChange) -> Expected {
        let change = &change.read();
        let second = change.timestamp.timestamp() - at(0).timestamp();
        if !change.process {
            let known = self.ids.get(&change.distinct_id).copied();
            let created = known.map_or(NEVER, |uuid| self.persons[&uuid].created);
            let is_later = known.is_some() && second > created + 60;
            return Expected {
                person: known.unwrap_or_else(|| person_uuid(team, &change.distinct_id)),
                created,
                properties: Properties::new(),
                mode: match is_later {
                    true => PersonMode::ForceUpgrade,
                    false => PersonMode::Propertyless,
                },
                refused: None,
            };
        }
        let mut refused = None;
        let mut identify = change.identify;
        if let Some(merge) = change
            .merge
            .as_ref()
            .filter(|m| m.source != change.distinct_id)
        {
            identify = merge.source != "null";
            let source = if identify {
                self.find(team, &merge.source)
            } else {
                None
            };
            let target = self.find(team, &change.distinct_id);
            if !identify {
                refused = Some(MergeRefusal::IllegalId);
            } else if source.is_some_and(|source| self.persons[&source].is_identified)
                && target.is_none()
                && merge.kind == MergeKind::Safe
            {
                refused = Some(MergeRefusal::SourceIdentified);
            } else if let (Some(source), None) = (source, target) {
                self.ids.insert(change.distinct_id.clone(), source);
            } else if let (Some(source), Some(target)) = (source, target) {
                if source == target {
                    // Nothing to do.
                } else if merge.kind == MergeKind::Safe && self.persons[&source].is_identified {
                    refused = Some(MergeRefusal::SourceIdentified);
                } else {
                    self.merge(source, target);
                }
            } else {
                let target = self.find_or_create(team, change);
                self.ids.insert(merge.source.clone(), target);
            }
        }
        let uuid = self.find_or_create(team, change);
        let person = self.persons.get_mut(&uuid).unwrap();
        person.is_identified |= identify;
        let before = person.properties.clone();
        for (key, value) in &change.set_once {
            person
                .properties
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        person.properties.extend(change.set.clone());
        for key in change.unset.iter().filter(|key| before.contains_key(*key)) {
            person.properties.remove(key);
        }
        Expected {
            person: uuid,
            created: person.created,
            properties: person.properties.clone(),
            mode: PersonMode::Full,
            refused,
        }
    }

    fn import(&mut self, new: &ImportedPerson) {
        let mut ids: Vec<_> = new.distinct_ids.iter().map(|(id, _)| id).collect();
        let is_old = new.created_at < at(LATER);
        if is_old
            && (self.deleted.contains(&new.uuid)
                || ids.iter().any(|id| self.deleted_ids.contains(*id)))
        {
            return;
        }
        if ids.iter().any(|id| *id != ids[0]) {
            ids.retain(|id| !self.split_ids.contains(*id));
            let is_known = |uuid| self.persons.contains_key(uuid) || self.merged.contains_key(uuid);
            if ids.is_empty() && !is_known(&new.uuid) {
                return;
            }
        }
        let uuid = self.merged.get(&new.uuid).copied().unwrap_or(new.uuid);
        let created = new.created_at.timestamp() - at(0).timestamp();
        let copy = Person {
            created,
            is_identified: new.is_identified,
            properties: new.properties.clone(),
        };
        if let Some(known) = self.persons.get_mut(&uuid) {
            for (key, value) in copy.properties {
                if is_first(&key) || !known.properties.contains_key(&key) {
                    known.properties.insert(key, value);
                }
            }
            known.created = known.created.min(created);
            known.is_identified |= copy.is_identified;
        } else {
            self.persons.insert(uuid, copy);
        }
        for id in ids {
            let Some(other) = self
                .ids
                .insert(id.clone(), uuid)
                .filter(|other| *other != uuid)
            else {
                continue;
            };
            let old = self.persons.remove(&other).unwrap();
            let person = self.persons.get_mut(&uuid).unwrap();
            for (key, value) in old.properties {
                if !is_first(&key) || !person.properties.contains_key(&key) {
                    person.properties.insert(key, value);
                }
            }
            person.created = person.created.min(old.created);
            person.is_identified |= old.is_identified;
            self.replace(other, uuid);
        }
    }

    fn delete(&mut self, uuid: Uuid) {
        self.persons.remove(&uuid);
        let ids = self.ids.iter().filter(|(_, person)| **person == uuid);
        self.deleted_ids.extend(ids.map(|(id, _)| id.clone()));
        self.ids.retain(|_, person| *person != uuid);
        self.deleted.push(uuid);
        self.deleted.extend(
            self.merged
                .iter()
                .filter(|(_, to)| **to == uuid)
                .map(|(old, _)| old),
        );
        self.merged.retain(|_, to| *to != uuid);
        let ids = &self.ids;
        self.events.retain(|(id, _)| ids.contains_key(id));
    }
}

#[derive(Debug, Clone)]
enum Step {
    /// The connection breaks at this round trip of the first try.
    Apply(Vec<PersonChange>, usize),
    Import(Vec<ImportedPerson>, usize),
    Delete(String),
    SplitOff(String),
}

/// Years after the tests run, so after every deletion in them.
const LATER: i64 = 1_000_000_000;

const IDS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];

fn id() -> impl Strategy<Value = String> {
    proptest::sample::select(&IDS[..]).prop_map(str::to_owned)
}

fn some_properties() -> impl Strategy<Value = Properties> {
    let key = proptest::sample::select(&["x", "y", "$initial_z"][..]);
    let value = prop_oneof![
        Just(json!(null)),
        (0..3).prop_map(Value::from),
        Just(json!([1.5]))
    ];
    let pairs = proptest::collection::vec((key, value), 0..3);
    pairs.prop_map(|pairs| {
        pairs
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect()
    })
}

fn a_change() -> impl Strategy<Value = PersonChange> {
    let source = prop_oneof![9 => id(), 1 => Just("null".to_owned())];
    let kind = prop_oneof![Just(MergeKind::Safe), Just(MergeKind::Force)];
    let merge = (source, kind).prop_map(|(source, kind)| Merge { source, kind });
    let unset = proptest::sample::select(&["x", "y"][..]);
    (
        id(),
        0..200_i64,
        proptest::bool::weighted(0.8),
        proptest::option::weighted(0.4, merge),
        (proptest::bool::weighted(0.2), any::<bool>()),
        (some_properties(), some_properties()),
        proptest::collection::vec(unset, 0..2),
        (any::<u128>(), any::<bool>()),
    )
        .prop_map(
            |(id, second, process, merge, (identify, force), (set, set_once), unset, last)| {
                let (uuid, is_large) = last;
                let change = PersonChange {
                    distinct_id: id,
                    event_uuid: Uuid::from_u128(uuid),
                    timestamp: at(second),
                    process,
                    merge,
                    identify,
                    force,
                    set,
                    set_once,
                    unset: unset.into_iter().map(str::to_owned).collect(),
                    unread: None,
                };
                if is_large { unread(change) } else { change }
            },
        )
}

fn an_import() -> impl Strategy<Value = ImportedPerson> {
    let ids = proptest::collection::vec((id(), 0..5_i64), 1..3);
    (
        0..4_u128,
        prop_oneof![3 => 0..200_i64, 1 => LATER..LATER + 200],
        any::<bool>(),
        0..5_i64,
        some_properties(),
        ids,
    )
        .prop_map(
            |(uuid, second, is_identified, version, properties, ids)| ImportedPerson {
                uuid: Uuid::from_u128(uuid),
                created_at: at(second),
                is_identified,
                version,
                properties,
                distinct_ids: ids,
            },
        )
}

fn a_step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => (proptest::collection::vec(a_change(), 1..12), 0..14_usize)
            .prop_map(|(changes, cut)| Step::Apply(changes, cut)),
        2 => (proptest::collection::vec(an_import(), 1..4), 0..14_usize)
            .prop_map(|(persons, cut)| Step::Import(persons, cut)),
        1 => id().prop_map(Step::Delete),
        1 => id().prop_map(Step::SplitOff),
    ]
}

/// The row with the highest version of each key, as ClickHouse has it.
async fn latest(setup: &Setup, team: TeamId, kind: &str, key: &str) -> HashMap<String, Value> {
    let rows: Vec<(Value,)> = sqlx::query_as(
        "SELECT DISTINCT ON (payload->>$3) payload FROM person_outbox
         WHERE kind = $2 AND payload->'team_id' = to_jsonb($1::bigint)
         ORDER BY payload->>$3, (payload->>'version')::bigint DESC, id DESC",
    )
    .bind(team)
    .bind(kind)
    .bind(key)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    let rows = rows.into_iter().map(|(row,)| row);
    rows.map(|row| (row[key].as_str().unwrap().to_owned(), row))
        .collect()
}

async fn compare(setup: &Setup, team: TeamId, model: &Model) -> Result<(), TestCaseError> {
    type Row = (Uuid, chrono::DateTime<chrono::Utc>, bool, Value, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT uuid, created_at, is_identified, properties, version FROM persons
         WHERE team_id = $1",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    let in_clickhouse = latest(setup, team, "person", "id").await;
    let mut persons = BTreeMap::new();
    for (uuid, created_at, is_identified, properties, version) in rows {
        let copy = &in_clickhouse[&uuid.to_string()];
        prop_assert_eq!(&copy["version"], &json!(version));
        prop_assert_eq!(&copy["is_deleted"], &json!(0));
        let stored: Value = serde_json::from_str(copy["properties"].as_str().unwrap()).unwrap();
        prop_assert_eq!(&stored, &properties);
        let person = Person {
            created: created_at.timestamp() - at(0).timestamp(),
            is_identified,
            properties: object(properties),
        };
        persons.insert(uuid, person);
    }
    prop_assert_eq!(&persons, &model.persons);
    for (uuid, row) in &in_clickhouse {
        let lives = model.persons.contains_key(&uuid.parse().unwrap());
        prop_assert_eq!(row["is_deleted"] == 0, lives, "{}", uuid);
    }

    let ids: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT distinct_id, uuid FROM person_distinct_ids AS id
         JOIN persons ON persons.id = person_id WHERE id.team_id = $1",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    prop_assert_eq!(&BTreeMap::from_iter(ids), &model.ids);

    // Queries find the right person for each event.
    let overrides = latest(setup, team, "override", "distinct_id").await;
    for (id, stored) in &model.events {
        let known = overrides.get(id).filter(|row| row["is_deleted"] == 0);
        let known = known.map(|row| row["person_id"].as_str().unwrap().parse().unwrap());
        let now = model
            .ids
            .get(id)
            .copied()
            .unwrap_or_else(|| person_uuid(team, id));
        prop_assert_eq!(known.unwrap_or(*stored), now, "event of {}", id);
    }
    Ok(())
}

async fn check(setup: &Setup, steps: Vec<Step>) -> Result<(), TestCaseError> {
    let team = new_team(&setup.context).await.id;
    let mut model = Model::default();
    for (number, step) in steps.into_iter().enumerate() {
        match step {
            Step::Apply(changes, cut) => {
                let batch = number.to_string();
                // With each change in a part of its own, or all at once.
                let store = match number % 2 {
                    0 => setup.store.with_parts_of(1),
                    _ => setup.store.clone(),
                };
                let broken = store.cut_at(cut);
                let first = broken.apply(team, &batch, changes.clone()).await;
                if first.is_err() {
                    compare(setup, team, &model).await?;
                }
                // Again after the error, or as if the answer had been lost.
                let results = store.apply(team, &batch, changes.clone()).await.unwrap();
                if let Ok(first) = first {
                    prop_assert_eq!(&first, &results);
                }
                for (change, result) in changes.iter().zip(&results) {
                    let result = Expected {
                        person: result.person_id,
                        created: result.created_at.timestamp() - at(0).timestamp(),
                        properties: (*result.properties).clone(),
                        mode: result.mode,
                        refused: result.refused,
                    };
                    prop_assert_eq!(&result, &model.apply(team, change), "{:?}", change);
                    model
                        .events
                        .push((change.distinct_id.clone(), result.person));
                }
            }
            Step::Import(persons, cut) => {
                let broken = setup.store.cut_at(cut);
                let first = broken.import(team, persons.clone()).await;
                if first.is_err() {
                    compare(setup, team, &model).await?;
                }
                setup.store.import(team, persons.clone()).await.unwrap();
                // Again after the error, or twice. That can matter if two of the copies
                // have the same distinct id: the second time, one was merged away, and
                // its `$initial_` values are for the other one.
                for _ in 0..=usize::from(first.is_ok()) {
                    for person in &persons {
                        model.import(person);
                    }
                }
            }
            Step::Delete(id) => {
                let ids = Selection::DistinctIds(vec![id.clone()]);
                let deleted = edit::delete(&setup.context, &setup.access(team), ids, EVENTS)
                    .await
                    .unwrap();
                let person = model.ids.get(&id).copied();
                prop_assert_eq!(deleted, usize::from(person.is_some()));
                if let Some(person) = person {
                    model.delete(person);
                }
            }
            Step::SplitOff(id) => {
                let Some(old) = model.ids.get(&id).copied() else {
                    continue;
                };
                let key = Key::Uuid(old);
                let split = Split::These(vec![id.clone()]);
                let done = edit::split(&setup.context, &setup.access(team), key, split).await;
                let others = model.ids.values().filter(|person| **person == old).count() > 1;
                prop_assert_eq!(done.is_ok(), others);
                if !others {
                    continue;
                }
                let new = setup.store.person(team, &id).await.unwrap().unwrap().uuid;
                let own = person_uuid(team, &id);
                prop_assert_eq!(new == own, !model.persons.contains_key(&own));
                let person = Person {
                    created: model.persons[&old].created,
                    is_identified: false,
                    properties: Properties::new(),
                };
                model.persons.insert(new, person);
                model.merged.remove(&new);
                model.split_ids.insert(id.clone());
                model.ids.insert(id, new);
            }
        }
        compare(setup, team, &model).await?;
    }
    Ok(())
}

#[test]
fn does_the_same_as_the_model() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let setup = runtime.block_on(Setup::new());
    let config = Config {
        failure_persistence: None,
        max_shrink_iters: 2_000,
        ..Config::default()
    };
    let steps = proptest::collection::vec(a_step(), 1..7);
    let mut runner = TestRunner::new(config);
    let result = runner.run(&steps, |steps| runtime.block_on(check(&setup, steps)));
    runtime.block_on(setup.finish());
    if let Err(error) = result {
        panic!("{error}");
    }
}

/// A call that needs every kind of round trip breaks at each of them.
#[tokio::test]
async fn a_break_at_each_round_trip() {
    let setup = Setup::new().await;
    let team = setup.team();
    let first = vec![
        super::support::change("a", 0, json!({"x": 1})),
        super::support::change("b", 1, json!({"y": 1})),
    ];
    setup.store.apply(team, "first", first).await.unwrap();
    let mut model_before = vec![];
    for table in [
        "persons",
        "person_distinct_ids",
        "person_outbox",
        "person_batches",
    ] {
        model_before.push(content(&setup, table).await);
    }
    let changes = vec![
        super::support::merge("a", 2, "b", MergeKind::Safe),
        super::support::merge("c", 3, "d", MergeKind::Safe),
        super::support::change("a", 4, json!({"z": 1})),
    ];
    let mut failed = 0;
    for step in 1.. {
        let store = setup.store.cut_at(step);
        if store.apply(team, "second", changes.clone()).await.is_ok() {
            break;
        }
        failed += 1;
        let mut now = vec![];
        for table in [
            "persons",
            "person_distinct_ids",
            "person_outbox",
            "person_batches",
        ] {
            now.push(content(&setup, table).await);
        }
        assert_eq!(now, model_before, "step {step}");
    }
    println!("broke at {failed} round trips");
    assert!(failed >= 11, "{failed}");
    let after = content(&setup, "person_outbox").await;
    setup.store.apply(team, "second", changes).await.unwrap();
    assert_eq!(content(&setup, "person_outbox").await, after);
    setup.finish().await;
}

async fn content(setup: &Setup, table: &str) -> Vec<String> {
    let sql = format!("SELECT r::text FROM {table} AS r ORDER BY 1");
    let rows = sqlx::query_scalar(sqlx::AssertSqlSafe(sql));
    rows.fetch_all(&setup.context.postgres).await.unwrap()
}
