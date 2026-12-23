//! `cargo nextest run -p app-persons --release --run-ignored only --no-capture measure`

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use app_core::persons::{MergeKind, PersonChange, PersonStore, Unread};
use serde_json::json;

use super::support::{Setup, change, merge, personless};

fn memory(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(name)).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        / 1024
}

/// About 1.5 KB of properties, of which one changes in each event.
fn event(person: usize, second: i64) -> PersonChange {
    let mut set = serde_json::Map::new();
    for n in 0..30 {
        set.insert(
            format!("property_{n}"),
            json!(format!("a value of person {person} {n:010}")),
        );
    }
    set.insert("last".into(), json!(second));
    change(&format!("user-{person}"), second, set.into())
}

#[tokio::test]
#[ignore = "a measurement"]
async fn measure_batches() {
    let setup = Setup::new().await;
    let mut second = 0;
    println!("events persons  kind        median ms   max ms  round trips  extra MB");
    for events in [1_000, 5_000] {
        for persons in [1, 100, 5_000] {
            for kind in [
                "new",
                "changes",
                "no changes",
                "new ids",
                "merges",
                "personless",
            ] {
                let team = app_core::testing::new_team(&setup.context).await.id;
                if kind != "new" {
                    let known = (0..persons.min(events)).map(|person| event(person, 0));
                    setup
                        .store
                        .apply(team, "known", known.collect())
                        .await
                        .unwrap();
                }
                let mut times = vec![];
                let (mut trips, mut extra) = (0, 0);
                for round in 0..5 {
                    second += 1;
                    if kind == "merges" {
                        let sources = (0..events).map(|n| {
                            let id = format!("anon-{round}-{n}");
                            PersonChange {
                                distinct_id: id,
                                ..event(n, 0)
                            }
                        });
                        let sources = sources.collect();
                        setup.store.apply(team, "sources", sources).await.unwrap();
                    }
                    let changes: Vec<_> = (0..events)
                        .map(|n| match kind {
                            "new" => event(n % persons + round * persons, second),
                            "changes" => event(n % persons, second * 10_000 + n as i64),
                            "no changes" => event(n % persons, 0),
                            "new ids" | "merges" => merge(
                                &format!("user-{}", n % persons),
                                second,
                                &format!("anon-{round}-{n}"),
                                MergeKind::Safe,
                            ),
                            _ => personless(&format!("user-{}", n % persons), 1),
                        })
                        .collect();
                    std::fs::write("/proc/self/clear_refs", "5").unwrap();
                    let before = memory("VmRSS");
                    let (store, taken) = setup.store.counting();
                    let started = Instant::now();
                    let results = store
                        .apply(team, &round.to_string(), changes)
                        .await
                        .unwrap();
                    times.push(started.elapsed());
                    drop(results);
                    trips = trips.max(taken.load(Ordering::SeqCst) + 1);
                    extra = extra.max(memory("VmHWM").saturating_sub(before));
                }
                times.sort_unstable();
                let ms = |time: Duration| time.as_secs_f64() * 1000.0;
                println!(
                    "{events:6} {persons:7}  {kind:10} {:10.1} {:8.1} {trips:12} {extra:9}",
                    ms(times[2]),
                    ms(times[4]),
                );
            }
        }
    }
    setup.finish().await;
}

#[tokio::test]
#[ignore = "a measurement"]
async fn measure_reads() {
    let setup = Setup::new().await;
    let persons = 300_000;
    for statement in [
        "INSERT INTO persons (team_id, uuid, created_at, properties)
         SELECT $1, gen_random_uuid(), now(), jsonb_build_object('email', 'user' || n
             || '@example.com', 'name', 'Person ' || n, 'text', repeat(md5(n::text), 20))
         FROM generate_series(1, 300000) AS n",
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
         SELECT $1, properties->>'name', id, 0 FROM persons WHERE team_id = $1",
    ] {
        setup.execute(statement).await;
    }
    sqlx::raw_sql("ANALYZE persons, person_distinct_ids")
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    let started = Instant::now();
    for n in 1..=1_000 {
        let id = format!("Person {}", n * 299);
        assert!(
            setup
                .store
                .person(setup.team(), &id)
                .await
                .unwrap()
                .is_some()
        );
    }
    println!(
        "{persons} persons; by distinct id: {:?}",
        started.elapsed() / 1_000
    );
    let (app, _) = crate::routes().split_for_parts();
    let app = app.with_state(setup.context.clone());
    for query in [
        "",
        "?distinct_id=Person%205",
        "?email=user5%40example.com",
        "?search=user5%40example.com",
        "?search=nobody",
    ] {
        let started = Instant::now();
        let uri = format!("/api/projects/{}/persons{query}", setup.team());
        let request = axum::http::Request::builder().uri(uri);
        let request = request.header("authorization", format!("Test {}", setup.team()));
        let request = request.body(axum::body::Body::empty()).unwrap();
        let response = tower::ServiceExt::oneshot(app.clone(), request)
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        println!("persons{query}: {:?}", started.elapsed());
    }
    setup.finish().await;
}

/// What one request of 10 KB can hold once it is unpacked.
#[tokio::test]
#[ignore = "a measurement"]
async fn measure_small_values() {
    let setup = Setup::new().await;
    let kinds = ["{\"\":0}", "{}", "[0]", "0"];
    println!("value   persons         ms  extra MB");
    for value in kinds {
        for persons in [1, 8] {
            let list = vec![value; (1 << 20) / (value.len() + 1)].join(",");
            let changes = (0..8).map(|n| PersonChange {
                unread: Some(Unread::Text {
                    set: format!("{{\"a\":[{list}]}}"),
                    set_once: "{}".into(),
                    unset: "[]".into(),
                }),
                ..change(
                    &format!("{value}-{persons}-{}", n % persons),
                    n as i64,
                    json!({}),
                )
            });
            let changes = changes.collect();
            std::fs::write("/proc/self/clear_refs", "5").unwrap();
            let before = memory("VmRSS");
            let started = Instant::now();
            let token = format!("{value}-{persons}");
            let results = setup.store.apply(setup.team(), &token, changes).await;
            assert_eq!(results.unwrap().len(), 8);
            let time = started.elapsed().as_millis();
            let extra = memory("VmHWM").saturating_sub(before);
            println!("{value:7} {persons:7} {time:10} {extra:9}");
        }
    }
    setup.finish().await;
}
