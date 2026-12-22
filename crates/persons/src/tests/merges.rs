//! What PostHog's own tests of identity merges expect, with our own data.

use app_core::persons::{MergeKind, MergeRefusal, PersonChange, PersonStore, person_uuid};
use serde_json::{Value, json};

use super::support::{Setup, at, change, merge, object, plain};

fn identified(id: &str, second: i64, set: Value) -> PersonChange {
    PersonChange {
        identify: true,
        ..change(id, second, set)
    }
}

struct Case {
    name: &'static str,
    /// Persons that exist, each made by its own call.
    before: Vec<PersonChange>,
    change: PersonChange,
    refused: Option<MergeRefusal>,
    /// Distinct ids, the id that the uuid comes from, properties, second of the
    /// creation, and if it is identified.
    after: Vec<(&'static [&'static str], &'static str, Value, i64, bool)>,
}

fn with(mut change: PersonChange, set: Value, once: Value) -> PersonChange {
    (change.set, change.set_once) = (object(set), object(once));
    change
}

fn cases() -> Vec<Case> {
    use MergeKind::{Force, Safe};
    vec![
        Case {
            name: "identify with neither known",
            before: vec![],
            change: with(
                merge("new", 5, "old", Safe),
                json!({"foo": "bar"}),
                json!({}),
            ),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({"foo": "bar"}), 5, true)],
        },
        Case {
            name: "identify with only the anonymous one known",
            before: vec![change("old", 0, json!({"a": 1}))],
            change: with(
                merge("new", 5, "old", Safe),
                json!({"b": 2}),
                json!({"a": 9}),
            ),
            refused: None,
            after: vec![(&["new", "old"], "old", json!({"a": 1, "b": 2}), 0, true)],
        },
        Case {
            name: "identify with only the new one known",
            before: vec![change("new", 0, json!({"a": 1}))],
            change: merge("new", 5, "old", Safe),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({"a": 1}), 0, true)],
        },
        Case {
            name: "both known and neither identified: the target wins conflicts",
            before: vec![
                change("old", 0, json!({"a": 1, "b": 2})),
                change("new", 3, json!({"b": 3, "c": 4, "d": 5})),
            ],
            change: with(
                merge("new", 5, "old", Safe),
                json!({"d": 6, "e": 7}),
                json!({"a": 8}),
            ),
            refused: None,
            after: vec![(
                &["new", "old"],
                "new",
                json!({"a": 1, "b": 3, "c": 4, "d": 6, "e": 7}),
                0,
                true,
            )],
        },
        Case {
            name: "the anonymous one is identified: refused",
            before: vec![
                identified("old", 0, json!({"a": 1})),
                change("new", 3, json!({})),
            ],
            change: with(merge("new", 5, "old", Safe), json!({"b": 1}), json!({})),
            refused: Some(MergeRefusal::SourceIdentified),
            after: vec![
                (&["old"], "old", json!({"a": 1}), 0, true),
                (&["new"], "new", json!({"b": 1}), 3, true),
            ],
        },
        Case {
            name: "the anonymous one is identified and the target is new: refused",
            before: vec![identified("old", 0, json!({"a": 1}))],
            change: with(merge("new", 5, "old", Safe), json!({"b": 1}), json!({})),
            refused: Some(MergeRefusal::SourceIdentified),
            after: vec![
                (&["old"], "old", json!({"a": 1}), 0, true),
                (&["new"], "new", json!({"b": 1}), 5, true),
            ],
        },
        Case {
            name: "$merge_dangerously of an identified one into a new id",
            before: vec![identified("old", 0, json!({"a": 1}))],
            change: merge("new", 5, "old", Force),
            refused: None,
            after: vec![(&["new", "old"], "old", json!({"a": 1}), 0, true)],
        },
        Case {
            name: "only the target is identified",
            before: vec![change("old", 0, json!({})), identified("new", 3, json!({}))],
            change: merge("new", 5, "old", Safe),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({}), 0, true)],
        },
        Case {
            name: "both identified: refused",
            before: vec![
                identified("old", 0, json!({})),
                identified("new", 3, json!({})),
            ],
            change: merge("new", 5, "old", Safe),
            refused: Some(MergeRefusal::SourceIdentified),
            after: vec![
                (&["old"], "old", json!({}), 0, true),
                (&["new"], "new", json!({}), 3, true),
            ],
        },
        Case {
            name: "$merge_dangerously with both identified",
            before: vec![
                identified("old", 0, json!({"a": 1})),
                identified("new", 3, json!({"a": 2})),
            ],
            change: merge("new", 5, "old", Force),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({"a": 2}), 0, true)],
        },
        Case {
            name: "both are the same person already",
            before: vec![merge("new", 0, "old", Safe)],
            change: with(merge("new", 5, "old", Safe), json!({"a": 1}), json!({})),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({"a": 1}), 0, true)],
        },
        Case {
            name: "the same person, and the other way round",
            before: vec![merge("new", 0, "old", Safe)],
            change: merge("old", 5, "new", Safe),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({}), 0, true)],
        },
        Case {
            name: "identify with its own id",
            before: vec![],
            change: merge("new", 5, "new", Safe),
            refused: None,
            after: vec![(&["new"], "new", json!({}), 5, true)],
        },
        Case {
            name: "identify with an illegal anonymous id",
            before: vec![],
            change: with(
                merge("new", 5, "undefined", Safe),
                json!({"a": 1}),
                json!({}),
            ),
            refused: Some(MergeRefusal::IllegalId),
            after: vec![(&["new"], "new", json!({"a": 1}), 5, false)],
        },
        Case {
            name: "$merge_dangerously with an illegal id",
            before: vec![change("new", 0, json!({}))],
            change: merge("new", 5, "[object Object]", Force),
            refused: Some(MergeRefusal::IllegalId),
            after: vec![(&["new"], "new", json!({}), 0, false)],
        },
        Case {
            name: "all ids of the merged person move",
            before: vec![
                change("one", 0, json!({"x": 1})),
                merge("one", 1, "two", Force),
                merge("one", 1, "three", Force),
                change("new", 3, json!({})),
            ],
            change: merge("new", 5, "two", Force),
            refused: None,
            after: vec![(
                &["new", "one", "three", "two"],
                "new",
                json!({"x": 1}),
                0,
                true,
            )],
        },
        Case {
            name: "an older target keeps its creation",
            before: vec![change("new", 0, json!({})), change("old", 3, json!({}))],
            change: merge("new", 5, "old", Safe),
            refused: None,
            after: vec![(&["new", "old"], "new", json!({}), 0, true)],
        },
        Case {
            name: "an event from before the person does not change its creation",
            before: vec![change("new", 3, json!({}))],
            change: change("new", 0, json!({"a": 1})),
            refused: None,
            after: vec![(&["new"], "new", json!({"a": 1}), 3, false)],
        },
    ]
}

#[tokio::test]
async fn posthogs_cases() {
    let mut setup = Setup::new().await;
    // Each case also in one call, where nothing of it is in the database yet.
    for together in [false, true] {
        for case in cases() {
            let name = format!("{}, together: {together}", case.name);
            let team = app_core::testing::new_team(&setup.context).await;
            setup.teams.insert(0, team);
            let team = setup.team();
            let result = if together {
                let changes = case.before.into_iter().chain([case.change]);
                setup.apply(changes.collect()).await.pop()
            } else {
                for change in case.before {
                    setup.apply(vec![change]).await;
                }
                setup.apply(vec![case.change]).await.pop()
            };
            assert_eq!(result.unwrap().refused, case.refused, "{name}");
            let persons = setup
                .number("SELECT count(*) FROM persons WHERE team_id = $1")
                .await;
            assert_eq!(persons as usize, case.after.len(), "{name}");
            let ids = "SELECT count(*) FROM person_distinct_ids WHERE team_id = $1";
            let expected: usize = case.after.iter().map(|person| person.0.len()).sum();
            assert_eq!(setup.number(ids).await as usize, expected, "{name}");
            for (ids, uuid, properties, second, is_identified) in case.after {
                for id in ids {
                    let person = setup.store.person(team, id).await.unwrap();
                    let person = person.unwrap_or_else(|| panic!("{name}: {id}"));
                    assert_eq!(person.uuid, person_uuid(team, uuid), "{name}: {id}");
                    assert_eq!(plain(&person.properties), properties, "{name}: {id}");
                    assert_eq!(person.created_at, at(second), "{name}: {id}");
                    assert_eq!(person.is_identified, is_identified, "{name}: {id}");
                }
            }
        }
    }
    setup.finish().await;
}
