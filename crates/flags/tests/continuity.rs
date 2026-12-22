//! Experience continuity and the state of the database.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing;
use app_flags::evaluate::{self, Selection, Subject};
use app_flags::store;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Project {
    context: Context,
    router: Router,
    team: Team,
}

async fn flag(context: &Context, team: &Team, key: &str, filters: Value) {
    sqlx::query(
        "INSERT INTO feature_flags (team_id, key, filters, ensure_experience_continuity) \
         VALUES ($1, $2, $3, true)",
    )
    .bind(team.id)
    .bind(key)
    .bind(filters)
    .execute(&context.postgres)
    .await
    .unwrap();
}

fn half() -> Value {
    json!({"groups": [{"properties": [], "rollout_percentage": 50}]})
}

impl Project {
    /// With two flags that need the stored id.
    async fn start() -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let context = testing::context_with(vec![team.clone()]);
        flag(&context, &team, "one", half()).await;
        flag(&context, &team, "two", half()).await;
        let router = app_flags::routes()
            .split_for_parts()
            .0
            .with_state(context.clone());
        Self {
            context,
            router,
            team,
        }
    }

    async fn person(&self, distinct_ids: &[&str]) -> i64 {
        sqlx::query_scalar(
            "WITH p AS (INSERT INTO persons (team_id, uuid, created_at) \
               VALUES ($1, gen_random_uuid(), now()) RETURNING id), \
             d AS (INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
               SELECT $1, d, p.id FROM p, unnest($2::text[]) d) SELECT id FROM p",
        )
        .bind(self.team.id)
        .bind(distinct_ids)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn overrides(&self, person: i64) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT flag_key, hash_key FROM flag_hash_key_overrides \
             WHERE team_id = $1 AND person_id = $2 ORDER BY flag_key",
        )
        .bind(self.team.id)
        .bind(person)
        .fetch_all(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn ask(&self, distinct_id: &str, anonymous_id: Option<&str>) -> Value {
        let mut body = json!({"token": self.team.api_token, "distinct_id": distinct_id});
        if let Some(id) = anonymous_id {
            body["$anon_distinct_id"] = id.into();
        }
        let request = Request::post("/flags/?v=2").header("content-type", "application/json");
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }
}

fn is_on(answer: &Value, key: &str) -> bool {
    assert_eq!(answer["errorsWhileComputingFlags"], false, "{answer}");
    answer["flags"][key]["enabled"].as_bool().unwrap()
}

fn expected(key: &str, id: &str) -> bool {
    evaluate::hash(&format!("{key}."), id, "") <= 0.5
}

/// An id that gets another result than `other`.
fn unlike(key: &str, other: &str) -> String {
    let mut ids = (0..).map(|number| format!("anon-{number}"));
    ids.find(|id| expected(key, id) != expected(key, other))
        .unwrap()
}

#[tokio::test]
async fn keeps_the_result_after_login() {
    let project = Project::start().await;
    let anonymous = unlike("one", "user");
    let person = project.person(&["user", &anonymous]).await;
    assert_eq!(
        is_on(&project.ask("user", None).await, "one"),
        expected("one", "user")
    );
    let answer = project.ask("user", Some(&anonymous)).await;
    for key in ["one", "two"] {
        assert_eq!(is_on(&answer, key), expected(key, &anonymous));
    }
    let kept = vec![
        ("one".into(), anonymous.clone()),
        ("two".into(), anonymous.clone()),
    ];
    assert_eq!(project.overrides(person).await, kept);
    // It stays, also without the earlier id and with a third one.
    assert_eq!(project.ask("user", None).await["flags"], answer["flags"]);
    assert_eq!(
        project.ask("user", Some("later")).await["flags"],
        answer["flags"]
    );
    assert_eq!(project.overrides(person).await, kept);
}

#[tokio::test]
async fn unknown_people_are_not_stored() {
    let project = Project::start().await;
    let anonymous = unlike("one", "user");
    // As long as there is no person, the id in the request decides.
    let answer = project.ask("user", Some(&anonymous)).await;
    println!("{}", answer["flags"]["one"]);
    assert_eq!(answer["errorsWhileComputingFlags"], false);
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM flag_hash_key_overrides WHERE team_id = $1")
            .bind(project.team.id)
            .fetch_one(&project.context.postgres)
            .await
            .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn parallel_requests_agree() {
    let project = Project::start().await;
    for round in 0..10 {
        let ids: Vec<String> = (0..8).map(|number| format!("a{round}-{number}")).collect();
        let user = format!("user{round}");
        let person = project.person(&[&user]).await;
        let requests = ids.iter().map(|id| project.ask(&user, Some(id)));
        let answers = futures::future::join_all(requests).await;
        let kept = project.overrides(person).await;
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].1, kept[1].1, "one request stored both");
        for answer in answers {
            for (key, id) in &kept {
                assert_eq!(
                    is_on(&answer, key),
                    expected(key, id),
                    "all give the stored one"
                );
            }
        }
    }
}

/// While requests come in, their persons are merged and deleted.
#[tokio::test]
async fn merges_at_the_same_time() {
    let project = Project::start().await;
    let postgres = &project.context.postgres;
    let team = project.team.id;
    for round in 0..20 {
        let (user, anonymous) = (format!("u{round}"), format!("a{round}"));
        let kept = project.person(&[&user]).await;
        let gone = project.person(&[&anonymous]).await;
        let merge = async {
            let mut transaction = postgres.begin().await.unwrap();
            for statement in [
                "UPDATE person_distinct_ids SET person_id = $2 WHERE team_id = $1 AND person_id = $3",
                "INSERT INTO flag_hash_key_overrides SELECT team_id, $2, flag_key, hash_key \
                 FROM flag_hash_key_overrides WHERE team_id = $1 AND person_id = $3 \
                 ON CONFLICT DO NOTHING",
                "DELETE FROM flag_hash_key_overrides WHERE team_id = $1 AND person_id = $3 AND $2 > 0",
                "DELETE FROM persons WHERE team_id = $1 AND id = $3 AND $2 > 0",
            ] {
                sqlx::query(statement)
                    .bind(team)
                    .bind(kept)
                    .bind(gone)
                    .execute(&mut *transaction)
                    .await?;
            }
            transaction.commit().await
        };
        let requests = (0..4).map(|_| project.ask(&user, Some(&anonymous)));
        let (answers, merged) = tokio::join!(futures::future::join_all(requests), merge);
        for answer in answers {
            assert_eq!(is_on(&answer, "one"), expected("one", &anonymous));
        }
        // A merge that met new rows is tried again by its owner.
        if let Err(error) = merged {
            let code = error.as_database_error().and_then(|error| error.code());
            assert!(
                matches!(code.as_deref(), Some("23503" | "40P01")),
                "{error}"
            );
        }
        let after = project.ask(&user, None).await;
        assert_eq!(is_on(&after, "one"), expected("one", &anonymous));
    }
}

#[tokio::test]
async fn a_broken_database_gives_no_wrong_value() {
    let project = Project::start().await;
    flag(
        &project.context,
        &project.team,
        "plain",
        json!({"groups": [{"properties": []}]}),
    )
    .await;
    let off = "UPDATE feature_flags SET ensure_experience_continuity = false \
               WHERE team_id = $1 AND key = 'plain'";
    sqlx::query(off)
        .bind(project.team.id)
        .execute(&project.context.postgres)
        .await
        .unwrap();
    let by_plan = json!({"groups": [{"properties": [
        {"key": "plan", "type": "person", "value": "pro", "operator": "is_not"}]}]});
    flag(&project.context, &project.team, "by-plan", by_plan).await;
    let definitions = store::store()
        .definitions(&project.context, &project.team)
        .await
        .unwrap();

    let closed = testing::context().postgres;
    closed.close().await;
    let mut subject = Subject {
        distinct_id: "user".into(),
        ..Subject::default()
    };
    subject.complete();
    let selection = Selection::default();
    let needs = evaluate::needs(&definitions, &selection, &subject);
    let stored = store::read_stored(&closed, project.team.id, &definitions, &subject, &needs).await;
    assert!(stored.properties_failed && stored.ids_failed);
    let settings = app_flags::matching::Settings {
        timezone: chrono_tz::UTC,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    };
    let result = evaluate::evaluate(
        &definitions,
        &selection,
        &subject,
        &needs,
        &stored,
        settings,
    );
    assert!(result.errors);
    let outcomes: HashMap<_, _> = result
        .flags
        .iter()
        .map(|(index, outcome)| (definitions.flags[*index].key.as_str(), outcome))
        .collect();
    assert!(outcomes["plain"].enabled && !outcomes["plain"].failed);
    assert_eq!(
        (outcomes["by-plan"].failed, outcomes["by-plan"].code),
        (true, "database_error")
    );
    assert_eq!(
        (outcomes["one"].failed, outcomes["one"].code),
        (true, "hash_key_override_error")
    );

    // Without any known definitions the answer is an error, not an empty list.
    let team = Team {
        id: app_core::ids::TeamId(-1),
        ..project.team.clone()
    };
    let context = Context {
        postgres: closed,
        ..testing::context_with(vec![team.clone()])
    };
    let router = app_flags::routes().split_for_parts().0.with_state(context);
    let body = json!({"token": team.api_token, "distinct_id": "x"}).to_string();
    let request = Request::post("/flags/?v=2").body(Body::from(body)).unwrap();
    assert_eq!(router.oneshot(request).await.unwrap().status(), 503);
}
