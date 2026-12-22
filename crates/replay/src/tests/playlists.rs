use super::*;

#[tokio::test]
async fn from_beginning_to_end() {
    let s = setup().await;
    s.store(&[
        upload(&s.team, "a", &json!([click(now() - 5000)])),
        upload(&s.team, "b", &json!([click(now())])),
    ])
    .await;
    assert_eq!(s.get("/playlists").await, json!({"results": []}));
    let input = json!({"name": "Bugs", "filters": {"events": ["a\u{e9}"]}});
    let made = s.call(Method::POST, "/playlists", Some(input)).await.json();
    let id = made["short_id"].as_str().unwrap();
    assert_eq!(
        (&made["name"], &made["description"], &made["created_by"]),
        (&json!("Bugs"), &json!(""), &json!(1))
    );
    assert_eq!(made["filters"], json!({"events": ["a\u{e9}"]}));
    let path = |rest: &str| format!("/playlists/{id}{rest}");
    for session in ["a", "b", "b"] {
        let added = s
            .call(Method::PUT, &path(&format!("/recordings/{session}")), None)
            .await;
        assert_eq!(added.status, StatusCode::NO_CONTENT);
    }
    assert_eq!(s.get(&path("")).await["recording_count"], 2);
    let items = async || {
        let items = s.get(&path("/recordings")).await;
        let items = items["results"].as_array().unwrap().iter();
        items
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(items().await, ["b", "a"]);

    let changed = s
        .call(Method::PATCH, &path(""), Some(json!({"description": "x"})))
        .await
        .json();
    assert_eq!(
        (&changed["name"], &changed["description"]),
        (&json!("Bugs"), &json!("x"))
    );
    assert_eq!(changed["filters"], made["filters"]);

    // Deleting a recording takes it out.
    s.call(Method::DELETE, "/a", None).await;
    assert_eq!(items().await, ["b"]);
    let remove = async || {
        s.call(Method::DELETE, &path("/recordings/b"), None)
            .await
            .status
    };
    assert_eq!(
        (remove().await, remove().await),
        (StatusCode::NO_CONTENT, StatusCode::NOT_FOUND)
    );
    let delete = async || s.call(Method::DELETE, &path(""), None).await.status;
    assert_eq!(
        (delete().await, delete().await),
        (StatusCode::NO_CONTENT, StatusCode::NOT_FOUND)
    );
    assert_eq!(s.get("/playlists").await, json!({"results": []}));
    let add = s.call(Method::PUT, &path("/recordings/b"), None).await;
    assert_eq!(add.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn invalid_input() {
    let s = setup().await;
    let made = s.call(Method::POST, "/playlists", Some(json!({}))).await;
    assert_eq!(made.status, StatusCode::CREATED);
    let path = format!("/playlists/{}", made.json()["short_id"].as_str().unwrap());
    for body in [
        json!({"name": 5}),
        json!({"filters": []}),
        json!([1]),
        json!({"name": "a\u{0}"}),
        json!({"name": "x".repeat(401)}),
        json!({"filters": {"a": "\u{0}"}}),
        json!({"description": "\u{0}"}),
    ] {
        for (method, path) in [(Method::POST, "/playlists"), (Method::PATCH, path.as_str())] {
            let answer = s.call(method, path, Some(body.clone())).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{body}");
        }
    }
    let missing = s
        .call(Method::PUT, &format!("{path}/recordings/none"), None)
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    // A full playlist.
    sqlx::query(
        "INSERT INTO recording_playlist_items (playlist_id, session_id) \
         SELECT id, 'old-' || n FROM recording_playlists, generate_series(1, 1000) n WHERE team_id = $1",
    )
    .bind(s.team.id)
    .execute(&s.context.postgres)
    .await
    .unwrap();
    s.store(&[upload(&s.team, "one-more", &json!([click(now())]))])
        .await;
    let full = s
        .call(Method::PUT, &format!("{path}/recordings/one-more"), None)
        .await;
    assert_eq!(full.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn changes_are_in_the_activity_log() {
    let s = setup().await;
    for session in ["a", "b", "c"] {
        s.store(&[upload(&s.team, session, &json!([click(now())]))])
            .await;
    }
    let made = s
        .call(Method::POST, "/playlists", Some(json!({"name": "secret"})))
        .await;
    let id = made.json()["short_id"].as_str().unwrap().to_owned();
    let path = |rest: &str| format!("/playlists/{id}{rest}");
    s.call(Method::PATCH, &path(""), Some(json!({"name": "secret 2"})))
        .await;
    // Adding it again changes nothing.
    for method in [Method::PUT, Method::PUT, Method::DELETE, Method::DELETE] {
        s.call(method, &path("/recordings/a"), None).await;
    }
    for _ in 0..2 {
        s.call(Method::DELETE, &path(""), None).await;
        s.call(Method::DELETE, "/a", None).await;
    }
    let ids = json!({"session_recording_ids": ["b", "c", "none"]});
    s.call(Method::POST, "/bulk_delete", Some(ids)).await;
    let found: Vec<(String, String, String, Value)> = sqlx::query_as(
        "SELECT scope, item_id, action, detail FROM activity_log \
         WHERE team_id = $1 AND user_id = 1 ORDER BY id",
    )
    .bind(s.team.id)
    .fetch_all(&s.context.postgres)
    .await
    .unwrap();
    let entry = |scope: &str, item: &str, action: &str, detail: Value| {
        (scope.to_owned(), item.to_owned(), action.to_owned(), detail)
    };
    let playlist = |action, detail| entry("SessionRecordingPlaylist", &id, action, detail);
    let expected = [
        playlist("created", json!({})),
        playlist("updated", json!({"fields": ["name"]})),
        playlist("updated", json!({"added": "a"})),
        playlist("updated", json!({"removed": "a"})),
        playlist("deleted", json!({})),
        entry("Replay", "a", "deleted", json!({})),
        entry("Replay", "b", "deleted", json!({})),
        entry("Replay", "c", "deleted", json!({})),
    ];
    assert_eq!(found, expected);
}

/// Recordings of two teams can have the same id.
#[tokio::test]
async fn a_deletion_leaves_playlists_of_other_teams() {
    let s = setup().await;
    let (mine, theirs) = (s.team.id.0, s.other.id.0);
    let mut paths = vec![];
    for (team, id) in [(&s.team, mine), (&s.other, theirs)] {
        s.store(&[upload(team, "s", &json!([click(now())]))]).await;
        let auth = format!("Test {id}");
        let make = s.call_as(&auth, id, Method::POST, "/playlists", Some(json!({})));
        let made = make.await.json();
        let path = format!("/playlists/{}", made["short_id"].as_str().unwrap());
        let add = format!("{path}/recordings/s");
        let added = s.call_as(&auth, id, Method::PUT, &add, None).await;
        assert_eq!(added.status, StatusCode::NO_CONTENT);
        paths.push((auth, id, path));
    }
    s.call(Method::DELETE, "/s", None).await;
    let mut counts = vec![];
    for (auth, id, path) in &paths {
        let playlist = s.call_as(auth, *id, Method::GET, path, None).await;
        counts.push(playlist.json()["recording_count"].clone());
    }
    assert_eq!(counts, [0, 1]);
}
