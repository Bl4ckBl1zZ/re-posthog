//! Links to one recording.

use super::*;

async fn open(s: &Setup, token: &str, rest: &str) -> Answer {
    let uri = format!("/api/shared_recordings/{token}{rest}");
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    super::request(&s.context, request).await
}

/// What the link gives: the status of all three endpoints, which is the same.
async fn status(s: &Setup, token: &str) -> u16 {
    let mut all = vec![];
    for rest in ["", "/blocks", "/snapshots"] {
        all.push(open(s, token, rest).await.status.as_u16());
    }
    all.dedup();
    assert_eq!(all.len(), 1, "{all:?}");
    all[0]
}

async fn share(s: &Setup, enabled: bool) -> Value {
    let body = json!({"enabled": enabled});
    let answer = s.call(Method::PATCH, "/s/sharing", Some(body)).await;
    assert_eq!(answer.status, StatusCode::OK);
    answer.json()
}

async fn shared() -> (Setup, CapturedReplay, String) {
    let s = setup().await;
    let shown = upload(&s.team, "s", &json!([click(now())]));
    let hidden = upload(&s.team, "hidden", &json!([click(now())]));
    s.store(&[shown.clone(), hidden]).await;
    let state = share(&s, true).await;
    let token = state["access_token"].as_str().unwrap().to_owned();
    (s, shown, token)
}

#[tokio::test]
async fn a_link_plays_one_recording() {
    let (s, shown, token) = shared().await;
    assert_eq!(status(&s, &token).await, 200);
    let body = open(&s, &token, "/snapshots").await.body;
    assert_eq!(sorted_lines(&body), lines(&shown));
    let blocks = open(&s, &token, "/blocks").await.json();
    assert_eq!(blocks, s.get("/s/blocks").await);
    let recording = open(&s, &token, "").await.json();
    let fields: Vec<_> = recording.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        fields,
        [
            "active_seconds",
            "end_time",
            "recording_duration",
            "snapshot_source",
            "start_time"
        ]
    );
    let bad = open(&s, &token, "/blocks?limit=0").await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    for wrong in ["x", "%00", "s", &token[1..], &token.to_uppercase()] {
        assert_eq!(status(&s, wrong).await, 404, "{wrong}");
    }
}

#[tokio::test]
async fn links_end() {
    let (s, _, token) = shared().await;
    let off = share(&s, false).await;
    assert_eq!(
        (&off["enabled"], &off["access_token"]),
        (&json!(false), &json!(token))
    );
    assert_eq!(status(&s, &token).await, 404);
    assert_eq!(share(&s, true).await["access_token"], json!(token));
    assert_eq!(status(&s, &token).await, 200);
    let renewed = s
        .call(Method::POST, "/s/sharing/refresh", None)
        .await
        .json();
    assert_eq!(renewed, s.get("/s/sharing").await);
    let new = renewed["access_token"].as_str().unwrap();
    assert_eq!(
        (status(&s, &token).await, status(&s, new).await),
        (404, 200)
    );
    // One with a time, as after a move.
    let end = async |hours: i64| {
        sqlx::query("UPDATE shared_links SET expires_at = $2 WHERE token = $1")
            .bind(new)
            .bind(Utc::now() + TimeDelta::hours(hours))
            .execute(&s.context.postgres)
            .await
            .unwrap();
    };
    end(1).await;
    assert_eq!(status(&s, new).await, 200);
    end(-1).await;
    assert_eq!(status(&s, new).await, 404);
    assert_eq!(s.get("/s/sharing").await["access_token"], Value::Null);
    let again = share(&s, true).await["access_token"].clone();
    let again = again.as_str().unwrap();
    assert_eq!(status(&s, again).await, 200);

    s.call(Method::DELETE, "/s", None).await;
    assert_eq!(status(&s, again).await, 404);
    let left = "SELECT count(*) FROM shared_links WHERE team_id = $1";
    let left: i64 = sqlx::query_scalar(left)
        .bind(s.team.id)
        .fetch_one(&s.context.postgres)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_password_keeps_the_link_shut() {
    let (s, _, token) = shared().await;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO shared_link_passwords (token, password_hash) VALUES ($1, 'x') RETURNING id",
    )
    .bind(&token)
    .fetch_one(&s.context.postgres)
    .await
    .unwrap();
    sqlx::query("UPDATE shared_links SET needs_password = true WHERE token = $1")
        .bind(&token)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    assert_eq!(status(&s, &token).await, 403);
    assert_eq!(s.get("/s/sharing").await["password_required"], true);
    let secrets = &s.context.secrets;
    for (link, password, expected) in [(&*token, id, 200), (&token, id + 1, 403), ("x", id, 403)] {
        let pass = app_core::sharing::pass(secrets, link, password);
        for rest in ["", "/blocks", "/snapshots"] {
            let request = Request::builder()
                .uri(format!("/api/shared_recordings/{token}{rest}"))
                .header("authorization", format!("Bearer {pass}"));
            let request = request.body(Body::empty()).unwrap();
            let answer = super::request(&s.context, request).await;
            assert_eq!(answer.status, expected, "{link} {password} {rest}");
        }
    }
    // A new link has the same password.
    let renewed = s.call(Method::POST, "/s/sharing/refresh", None).await;
    let renewed = renewed.json();
    assert_eq!(renewed["password_required"], true);
    let new = renewed["access_token"].as_str().unwrap();
    let moved = "DELETE FROM shared_link_passwords WHERE token = $1 AND id = $2";
    let moved = sqlx::query(moved).bind(new).bind(id);
    let moved = moved.execute(&s.context.postgres).await.unwrap();
    assert_eq!(moved.rows_affected(), 1);
    // Without any it lets in nobody, until somebody says that everybody may come in.
    assert_eq!(status(&s, new).await, 403);
    share(&s, false).await;
    assert_eq!(share(&s, true).await["password_required"], true);
    assert_eq!(status(&s, new).await, 403);
    let everybody = json!({"enabled": true, "password_required": false});
    s.call(Method::PATCH, "/s/sharing", Some(everybody)).await;
    assert_eq!(status(&s, new).await, 200);
}

#[tokio::test]
async fn sharing_at_once_makes_one_link() {
    let s = setup().await;
    s.store(&[upload(&s.team, "s", &json!([click(now())]))])
        .await;
    assert_eq!(s.get("/s/sharing").await["enabled"], false);
    let all = futures::future::join_all((0..8).map(|_| share(&s, true))).await;
    assert!(
        all.iter()
            .all(|state| state["access_token"] == all[0]["access_token"])
    );
    for body in [
        json!({}),
        json!({"enabled": "yes"}),
        json!({"enabled": true, "x": 1}),
    ] {
        let answer = s.call(Method::PATCH, "/s/sharing", Some(body)).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn an_organisation_can_turn_links_off() {
    let (s, _, token) = shared().await;
    let organization = app_core::testing::own_organization(&s.context, &s.team).await;
    let set = async |allowed: bool| {
        sqlx::query("UPDATE organizations SET allow_publicly_shared_resources = $2 WHERE id = $1")
            .bind(organization)
            .bind(allowed)
            .execute(&s.context.postgres)
            .await
            .unwrap();
    };
    set(false).await;
    assert_eq!(status(&s, &token).await, 404);
    assert_eq!(s.get("/s/sharing").await["enabled"], false);
    let on = Some(json!({"enabled": true}));
    for (method, path, body) in [
        (Method::PATCH, "/s/sharing", on),
        (Method::POST, "/s/sharing/refresh", None),
    ] {
        let refused = s.call(method, path, body).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        assert!(
            refused.json()["detail"]
                .as_str()
                .unwrap()
                .contains("Public links")
        );
    }
    set(true).await;
    assert_eq!(status(&s, &token).await, 200);
}

#[tokio::test]
async fn the_console_and_the_requests_can_stay_private() {
    let (s, _, _) = shared().await;
    assert_eq!(s.get("/s/sharing").await["show_inspector"], true);
    let hide = json!({"enabled": true, "show_inspector": false});
    let hidden = s.call(Method::PATCH, "/s/sharing", Some(hide)).await.json();
    assert_eq!(hidden["show_inspector"], false);
    // A new link does as the one before.
    let renewed = s.call(Method::POST, "/s/sharing/refresh", None).await;
    assert_eq!(renewed.json()["show_inspector"], false);
    assert_eq!(share(&s, true).await["show_inspector"], false);
}
