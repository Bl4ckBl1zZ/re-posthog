//! Who has watched what, and small facts about several recordings.

use super::*;

async fn mark(s: &Setup, ids: &[&str], viewed: bool) -> StatusCode {
    let body = json!({"session_recording_ids": ids, "viewed": viewed});
    s.call(Method::POST, "/viewed", Some(body)).await.status
}

/// Recordings `a` to `c`, `a` the oldest.
async fn three() -> Setup {
    let s = setup().await;
    let start = now() - 60_000;
    let uploads: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .zip(0..)
        .map(|(id, n)| upload(&s.team, id, &json!([click(start + n * 1000)])))
        .collect();
    s.store(&uploads).await;
    s
}

/// Somebody else in the same project.
async fn seen_by_another(s: &Setup, session: &str) {
    let email = format!("{}@example.com", Uuid::new_v4().simple());
    sqlx::query(
        "WITH other AS (INSERT INTO users (email, name) VALUES ($3, 'Ada') RETURNING id) \
         INSERT INTO recording_views (team_id, session_id, user_id) SELECT $1, $2, id FROM other",
    )
    .bind(s.team.id)
    .bind(session)
    .bind(email)
    .execute(&s.context.postgres)
    .await
    .unwrap();
}

#[tokio::test]
async fn marks_are_shown_and_hide() {
    let s = three().await;
    assert_eq!(mark(&s, &["a", "none"], true).await, StatusCode::NO_CONTENT);
    seen_by_another(&s, "b").await;
    let a = s.get("/a").await;
    assert_eq!((&a["viewed"], &a["viewers"]), (&json!(true), &json!([])));
    let list = s.get("").await;
    let marks: Vec<_> = list["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (one["id"].as_str().unwrap(), &one["viewed"], &one["viewers"]))
        .collect();
    let (yes, no, none) = (json!(true), json!(false), json!([]));
    let ada = json!(["Ada"]);
    assert_eq!(
        marks,
        [("c", &no, &none), ("b", &no, &ada), ("a", &yes, &none)]
    );
    assert_eq!(s.listed("hide_viewed=mine").await, ["c", "b"]);
    assert_eq!(s.listed("hide_viewed=anybody").await, ["c"]);
    assert_eq!(s.listed("hide_viewed=mine&limit=1").await, ["c"]);
    assert_eq!(mark(&s, &["a"], false).await, StatusCode::NO_CONTENT);
    assert_eq!(s.listed("hide_viewed=mine").await, ["c", "b", "a"]);
}

#[tokio::test]
async fn marks_go_with_the_recording() {
    let s = three().await;
    mark(&s, &["a", "b"], true).await;
    s.call(Method::DELETE, "/a", None).await;
    let left: Vec<String> =
        sqlx::query_scalar("SELECT session_id FROM recording_views WHERE team_id = $1")
            .bind(s.team.id)
            .fetch_all(&s.context.postgres)
            .await
            .unwrap();
    assert_eq!(left, ["b"]);
    // It cannot be watched any more.
    mark(&s, &["a"], true).await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recording_views WHERE team_id = $1")
        .bind(s.team.id)
        .fetch_one(&s.context.postgres)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn which_sessions_have_a_recording() {
    let s = three().await;
    s.call(Method::DELETE, "/b", None).await;
    let body = json!({"session_ids": ["a", "b", "none", "not an id \u{0}"]});
    let answer = s.call(Method::POST, "/batch_check_exists", Some(body)).await;
    let expected = json!({"a": true, "b": false, "none": false, "not an id \u{0}": false});
    assert_eq!(answer.json()["results"], expected);
    let empty = json!({"session_ids": []});
    let empty = s.call(Method::POST, "/batch_check_exists", Some(empty)).await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn live_ones_are_counted() {
    let s = setup().await;
    assert_eq!(s.get("/live").await, json!({"count": 0}));
    s.store(&[
        upload(&s.team, "now", &json!([click(now())])),
        upload(&s.team, "over", &json!([click(now() - 1_800_000)])),
        upload(&s.other, "elsewhere", &json!([click(now())])),
    ])
    .await;
    assert_eq!(s.get("/live").await, json!({"count": 1}));
}

#[tokio::test]
async fn what_a_session_was_made_with() {
    let s = three().await;
    let start = now() - 60_000;
    let event = |session: &str, at: i64, team: &Team, properties: Value| {
        json!({"team_id": team.id, "uuid": Uuid::new_v4(), "event": "x", "distinct_id": "x",
            "timestamp": time(at).format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            "session_id": session, "properties": properties.to_string()})
        .to_string()
    };
    let rows = [
        // From a server, which knows no browser.
        event("a", start, &s.team, json!({"$lib": "posthog-node"})),
        event(
            "a",
            start + 1,
            &s.team,
            json!({"$lib": "web", "$browser": "Firefox", "$screen_width": 1280, "secret": "x"}),
        ),
        event("a", start + 2, &s.team, json!({"$browser": "Chrome"})),
        event("b", start, &s.team, json!({"$os": {"not": "a text"}})),
        event("c", start, &s.other, json!({"$browser": "Safari"})),
    ];
    let insert = "INSERT INTO events FORMAT JSONEachRow";
    let insert = s.context.clickhouse.statement(insert);
    insert.insert(rows.join("\n").into(), None).await.unwrap();
    // `["a","b","c","none"]`
    let ids = "%5B%22a%22%2C%22b%22%2C%22c%22%2C%22none%22%5D";
    let found = s.get(&format!("/properties?session_ids={ids}")).await;
    let expected = json!({
        "a": {"$lib": "posthog-node", "$browser": "Firefox", "$screen_width": 1280},
        "b": {},
    });
    assert_eq!(found["results"], expected);
    let wrong = s.call(Method::GET, "/properties?session_ids=x", None).await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
}
