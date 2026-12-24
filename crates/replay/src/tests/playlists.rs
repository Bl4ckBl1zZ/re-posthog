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

async fn three() -> (Setup, String) {
    let s = setup().await;
    let start = now() - 60_000;
    let uploads: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .zip(0..)
        .map(|(id, n)| upload(&s.team, id, &json!([click(start + n * 1000)])))
        .collect();
    s.store(&uploads).await;
    let made = s
        .call(Method::POST, "/playlists", Some(json!({"name": "Bugs"})))
        .await;
    let id = made.json()["short_id"].as_str().unwrap().to_owned();
    (s, id)
}

#[tokio::test]
async fn several_at_once() {
    let (s, id) = three().await;
    let change = async |what: &str, ids: Value| {
        let path = format!("/playlists/{id}/recordings/{what}");
        let body = json!({"session_recording_ids": ids});
        s.call(Method::POST, &path, Some(body)).await
    };
    let added = change("bulk_add", json!(["a", "b", "b", "none", "\u{0}"])).await;
    assert_eq!(added.json(), json!({"changed_count": 2}));
    let added = change("bulk_add", json!(["b", "c"])).await;
    assert_eq!(added.json(), json!({"changed_count": 1}));
    let removed = change("bulk_remove", json!(["a", "none"])).await;
    assert_eq!(removed.json(), json!({"changed_count": 1}));
    let playlist = s.get(&format!("/playlists/{id}")).await;
    assert_eq!(playlist["recording_count"], 2);
    assert!(playlist["updated_at"].as_str() > playlist["created_at"].as_str());
    for ids in [json!([]), json!("a")] {
        let answer = change("bulk_add", ids).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    }
    let missing = s
        .call(
            Method::POST,
            "/playlists/none/recordings/bulk_add",
            Some(json!({"session_recording_ids": ["a"]})),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn copies_pins_and_what_is_watched() {
    let (s, id) = three().await;
    for session in ["a", "b"] {
        s.call(
            Method::PUT,
            &format!("/playlists/{id}/recordings/{session}"),
            None,
        )
        .await;
    }
    let seen = json!({"session_recording_ids": ["a", "c"], "viewed": true});
    s.call(Method::POST, "/viewed", Some(seen)).await;
    let copy = s
        .call(Method::POST, "/playlists", Some(json!({"copy_of": id})))
        .await
        .json();
    assert_eq!(
        (
            &copy["name"],
            &copy["recording_count"],
            &copy["watched_count"]
        ),
        (&json!("Bugs (copy)"), &json!(2), &json!(1))
    );
    let missing = json!({"copy_of": "none"});
    let missing = s.call(Method::POST, "/playlists", Some(missing)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    let path = format!("/playlists/{id}");
    let before = s.get(&path).await;
    let pinned = s
        .call(Method::PATCH, &path, Some(json!({"pinned": true})))
        .await
        .json();
    assert_eq!(
        (&pinned["pinned"], &pinned["updated_at"]),
        (&json!(true), &before["updated_at"])
    );
    assert_eq!(pinned["created_by_name"], "user1@example.com");

    s.call(Method::DELETE, &format!("{path}/recordings/b"), None)
        .await;
    let list = s.get("/playlists?session_id=b").await;
    let contains: Vec<_> = list["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (one["name"].as_str().unwrap(), &one["contains"]))
        .collect();
    assert_eq!(
        contains,
        [("Bugs (copy)", &json!(true)), ("Bugs", &json!(false))]
    );
    assert_eq!(s.get(&path).await["contains"], Value::Null);
}

#[tokio::test]
async fn a_deleted_one_comes_back() {
    let (s, id) = three().await;
    let path = format!("/playlists/{id}");
    for session in ["a", "b"] {
        s.call(Method::PUT, &format!("{path}/recordings/{session}"), None)
            .await;
    }
    s.call(Method::DELETE, &path, None).await;
    // This one goes in the meantime.
    s.call(Method::DELETE, "/a", None).await;
    let back = json!({"deleted": false});
    for _ in 0..2 {
        let answer = s.call(Method::PATCH, &path, Some(back.clone())).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.json()["recording_count"], 1);
    }
    let missing = s.call(Method::PATCH, "/playlists/none", Some(back)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let wrong = json!({"deleted": true});
    let wrong = s.call(Method::PATCH, &path, Some(wrong)).await;
    assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn lists_that_are_always_there() {
    let (s, _) = three().await;
    for id in ["b", "a"] {
        let seen = json!({"session_recording_ids": [id], "viewed": true});
        s.call(Method::POST, "/viewed", Some(seen)).await;
    }
    s.call(Method::PATCH, "/c/sharing", Some(json!({"enabled": true})))
        .await;
    let all = s.get("/built_in_playlists").await;
    let expected = json!([
        {"kind": "history", "recording_count": 2, "watched_count": 2},
        {"kind": "commented", "recording_count": 0, "watched_count": 0},
        {"kind": "shared", "recording_count": 1, "watched_count": 0},
        {"kind": "expiring", "recording_count": 0, "watched_count": 0},
    ]);
    assert_eq!(all["results"], expected);
    let items = async |kind: &str| -> Vec<String> {
        let items = s
            .get(&format!("/built_in_playlists/{kind}/recordings"))
            .await;
        let items = items["results"].as_array().unwrap().iter();
        items
            .map(|one| one["id"].as_str().unwrap().into())
            .collect()
    };
    // The last one that was watched comes first, not the newest.
    assert_eq!(items("history").await, ["a", "b"]);
    assert_eq!(items("shared").await, ["c"]);
    assert!(items("expiring").await.is_empty());
    let none = s.call(Method::GET, "/built_in_playlists/x/recordings", None);
    assert_eq!(none.await.status, StatusCode::NOT_FOUND);
}
