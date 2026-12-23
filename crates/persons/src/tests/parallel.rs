//! Many writers at once on the same few persons.

use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::persons::{GroupChange, ImportedPerson, MergeKind, PersonChange, PersonStore};
use serde_json::json;
use uuid::Uuid;

use super::support::{Setup, at, change, merge, object};
use crate::edit::{self, Key};

const IDS: u64 = 12;

/// Small and repeatable.
fn random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn some_id(state: &mut u64) -> String {
    format!("id{}", random(state) % IDS)
}

/// Adds a property with a name of its own to a distinct id in each call. Returns
/// the pairs, all of which must be there in the end.
async fn write(setup: Arc<Setup>, worker: u64, rounds: u64) -> Vec<(String, String)> {
    let mut state = 0x9E37_79B9 * (worker + 1);
    let mut written = vec![];
    let team = setup.team();
    for round in 0..rounds {
        let mark = format!("w{worker}_{round}");
        let id = some_id(&mut state);
        let set = json!({&mark: round});
        match worker % 4 {
            // Merges in all directions, also in cycles in one call.
            0 | 1 => {
                let kind = [MergeKind::Safe, MergeKind::Force][(random(&mut state) % 2) as usize];
                let other = some_id(&mut state);
                let changes = vec![
                    PersonChange {
                        set: object(set),
                        ..merge(&id, 1, &other, kind)
                    },
                    merge(&other, 2, &some_id(&mut state), MergeKind::Force),
                    merge(&some_id(&mut state), 3, &id, MergeKind::Force),
                    change(&other, 4, json!({"last": &mark})),
                ];
                setup.store.apply(team, &mark, changes).await.unwrap();
            }
            2 => {
                let person = ImportedPerson {
                    uuid: Uuid::from_u128(u128::from(random(&mut state) % 5)),
                    created_at: at(0),
                    is_identified: false,
                    version: 1,
                    properties: object(set),
                    distinct_ids: vec![(id.clone(), 1), (some_id(&mut state), 1)],
                };
                setup.store.import(team, vec![person]).await.unwrap();
            }
            _ => {
                let Some(person) = setup.store.person(team, &id).await.unwrap() else {
                    continue;
                };
                let key = Key::Uuid(person.uuid);
                let access = setup.access(team);
                let done = edit::set_properties(&setup.context, &access, key, object(set), vec![]);
                match done.await {
                    Ok(_) => {}
                    // Merged since we looked.
                    Err(ApiError::NotFound) => continue,
                    Err(error) => panic!("{error:?}"),
                }
            }
        }
        written.push((id, mark));
    }
    written
}

/// As the flags do it: only the foreign key protects these.
async fn write_flags(setup: Arc<Setup>, rounds: u64) -> Vec<(String, String)> {
    let mut state = 77;
    let mut written = vec![];
    for round in 0..rounds {
        let (id, flag) = (some_id(&mut state), format!("flag{round}"));
        let insert = sqlx::query(
            "INSERT INTO flag_hash_key_overrides (team_id, person_id, flag_key, hash_key)
             SELECT team_id, person_id, $3, 'x' FROM person_distinct_ids
             WHERE team_id = $1 AND distinct_id = $2",
        );
        let insert = insert.bind(setup.team()).bind(&id).bind(&flag);
        match insert.execute(&setup.context.postgres).await {
            Ok(done) if done.rows_affected() == 1 => written.push((id, flag)),
            Ok(_) => {}
            Err(error) => {
                let code = error.as_database_error().and_then(|error| error.code());
                assert_eq!(code.as_deref(), Some("23503"), "{error}");
            }
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    written
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_lost_and_nobody_deadlocks() {
    let setup = Arc::new(Setup::with_connections(12).await);
    let team = setup.team();
    let flags = tokio::spawn(write_flags(setup.clone(), 300));
    let workers = (0..12).map(|worker| tokio::spawn(write(setup.clone(), worker, 40)));
    let mut written = vec![];
    for worker in workers.collect::<Vec<_>>() {
        written.extend(worker.await.unwrap());
    }
    assert!(written.len() > 300, "{}", written.len());
    for (id, mark) in &written {
        let person = setup.store.person(team, id).await.unwrap().unwrap();
        assert!(person.properties.contains_key(mark), "{mark} of {id}");
    }
    let flags = flags.await.unwrap();
    assert!(flags.len() > 50, "{}", flags.len());
    for (id, flag) in flags {
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM flag_hash_key_overrides JOIN person_distinct_ids
                 USING (team_id, person_id) WHERE team_id = $1 AND distinct_id = $2
                 AND flag_key = $3)",
        )
        .bind(team)
        .bind(&id)
        .bind(&flag)
        .fetch_one(&setup.context.postgres)
        .await
        .unwrap();
        assert!(found, "{flag} of {id}");
    }
    let lonely = "SELECT count(*) FROM persons WHERE team_id = $1 AND NOT EXISTS
        (SELECT FROM person_distinct_ids WHERE person_id = persons.id)";
    assert_eq!(setup.number(lonely).await, 0);
    let overrides = setup.latest("override", "distinct_id").await;
    for (id, row) in overrides {
        let person = setup.store.person(team, &id).await.unwrap().unwrap();
        assert_eq!(row["person_id"], json!(person.uuid), "{id}");
    }
    Arc::into_inner(setup).unwrap().finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn groups_and_their_types() {
    let setup = Arc::new(Setup::with_connections(12).await);
    let project = setup.teams[0].project_id;
    let workers = (0..10).map(|worker| {
        let setup = setup.clone();
        tokio::spawn(async move {
            for round in 0..20 {
                let group = |key: usize| GroupChange {
                    unread: None,
                    type_index: 0,
                    key: key.to_string(),
                    set: object(json!({format!("w{worker}_{round}"): 1})),
                    timestamp: at(0),
                };
                // In different orders.
                let changes = vec![group((worker + round) % 3), group(round % 3)];
                setup
                    .store
                    .apply_groups(setup.team(), changes)
                    .await
                    .unwrap();
            }
            let name = format!("type{}", worker % 7);
            (
                name.clone(),
                setup.store.group_index(project, &name).await.unwrap(),
            )
        })
    });
    let mut found = vec![];
    for worker in workers.collect::<Vec<_>>() {
        found.push(worker.await.unwrap());
    }
    let types = setup.store.group_types(project).await.unwrap();
    assert_eq!(types.len(), 5);
    for (name, index) in found {
        let known = types.iter().find(|(known, _)| *known == name);
        assert_eq!(index, known.map(|(_, index)| *index), "{name}");
    }
    for worker in 0..10 {
        for round in 0..20 {
            let key = ((worker + round) % 3).to_string();
            let group = setup
                .store
                .group_properties(setup.team(), 0, &key)
                .await
                .unwrap();
            assert!(group.unwrap().contains_key(&format!("w{worker}_{round}")));
        }
    }
    Arc::into_inner(setup).unwrap().finish().await;
}
