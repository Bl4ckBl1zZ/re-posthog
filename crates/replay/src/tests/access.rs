//! Who may call what, for every endpoint.

use app_core::auth::{Authorizer, ProjectAccess, Scope, TeamAccess};
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use async_trait::async_trait;
use axum::http::HeaderMap;

use super::*;

/// Method, path, body, and if it changes something.
fn endpoints(playlist: &str) -> Vec<(Method, String, Option<Value>, bool)> {
    let (get, post, delete) = (Method::GET, Method::POST, Method::DELETE);
    let bulk = json!({"session_recording_ids": ["s"]});
    let marked = json!({"session_recording_ids": ["s"], "viewed": true});
    vec![
        (get.clone(), String::new(), None, false),
        (get.clone(), "/s".into(), None, false),
        (get.clone(), "/s/blocks".into(), None, false),
        (get.clone(), "/s/snapshots".into(), None, false),
        (get.clone(), "/s/events".into(), None, false),
        (get.clone(), "/s/console".into(), None, false),
        (get.clone(), "/s/sharing".into(), None, false),
        (
            Method::PATCH,
            "/s/sharing".into(),
            Some(json!({"enabled": true})),
            true,
        ),
        (post.clone(), "/s/sharing/refresh".into(), None, true),
        (post.clone(), "/viewed".into(), Some(marked), false),
        (
            post.clone(),
            "/batch_check_exists".into(),
            Some(json!({"session_ids": ["s"]})),
            false,
        ),
        (get.clone(), "/live".into(), None, false),
        (
            get.clone(),
            "/properties?session_ids=%5B%22s%22%5D".into(),
            None,
            false,
        ),
        (get.clone(), "/built_in_playlists".into(), None, false),
        (
            get.clone(),
            "/built_in_playlists/history/recordings".into(),
            None,
            false,
        ),
        (
            post.clone(),
            format!("/playlists/{playlist}/recordings/bulk_add"),
            Some(bulk.clone()),
            true,
        ),
        (
            post.clone(),
            format!("/playlists/{playlist}/recordings/bulk_remove"),
            Some(bulk.clone()),
            true,
        ),
        (get.clone(), "/playlists".into(), None, false),
        (get.clone(), format!("/playlists/{playlist}"), None, false),
        (
            get,
            format!("/playlists/{playlist}/recordings"),
            None,
            false,
        ),
        (
            post.clone(),
            "/playlists".into(),
            Some(json!({"name": "x"})),
            true,
        ),
        (
            Method::PATCH,
            format!("/playlists/{playlist}"),
            Some(json!({"name": "x"})),
            true,
        ),
        (
            Method::PUT,
            format!("/playlists/{playlist}/recordings/s"),
            None,
            true,
        ),
        (
            delete.clone(),
            format!("/playlists/{playlist}/recordings/s"),
            None,
            true,
        ),
        (delete.clone(), format!("/playlists/{playlist}"), None, true),
        (delete, "/s".into(), None, true),
        (post, "/bulk_delete".into(), Some(bulk), true),
    ]
}

struct NoScopes;

#[async_trait]
impl Authorizer for NoScopes {
    async fn team(&self, _: &HeaderMap, _: TeamId, _: Scope) -> Result<TeamAccess, ApiError> {
        Err(ApiError::Forbidden)
    }

    async fn instance_admin(&self, _: &HeaderMap, _: bool) -> Result<UserId, ApiError> {
        Err(ApiError::Forbidden)
    }

    async fn project(
        &self,
        _: &HeaderMap,
        _: ProjectId,
        _: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        Err(ApiError::Forbidden)
    }

    async fn sdk(&self, _: &HeaderMap, _: Option<&str>, _: Scope) -> Result<TeamAccess, ApiError> {
        Err(ApiError::Forbidden)
    }
}

async fn with_playlist() -> (Setup, String) {
    let s = setup().await;
    s.store(&[upload(&s.team, "s", &json!([click(now())]))])
        .await;
    let made = s
        .call(Method::POST, "/playlists", Some(json!({"name": "mine"})))
        .await;
    assert_eq!(made.status, StatusCode::CREATED);
    let playlist = made.json()["short_id"].as_str().unwrap().to_owned();
    let added = s
        .call(
            Method::PUT,
            &format!("/playlists/{playlist}/recordings/s"),
            None,
        )
        .await;
    assert_eq!(added.status, StatusCode::NO_CONTENT);
    (s, playlist)
}

#[tokio::test]
async fn every_endpoint_checks_the_caller() {
    let (mut s, playlist) = with_playlist().await;
    let (team, other) = (s.team.id.0, s.other.id.0);
    // A new endpoint has to be added here.
    let documented = crate::routes().into_openapi().paths.paths;
    let documented: usize = documented
        .iter()
        // The others are for strangers, see `sharing`.
        .filter(|(path, _)| !path.starts_with("/api/shared_recordings/"))
        .map(|(_, path)| {
            let operations = [&path.get, &path.post, &path.put, &path.patch, &path.delete];
            operations.into_iter().flatten().count()
        })
        .sum();
    assert_eq!(documented, endpoints("x").len());

    for (method, path, body, changes) in endpoints(&playlist) {
        let name = format!("{method} {path}");
        let call = async |auth: &str| {
            let answer = s
                .call_as(auth, team, method.clone(), &path, body.clone())
                .await;
            answer.status
        };
        assert_eq!(call("").await, StatusCode::UNAUTHORIZED, "{name}");
        assert_eq!(
            call(&format!("Test {other}")).await,
            StatusCode::NOT_FOUND,
            "{name}"
        );
        if changes {
            let readonly = call(&format!("Test {team} readonly")).await;
            assert_eq!(readonly, StatusCode::FORBIDDEN, "{name}");
        }
    }
    let fake = std::mem::replace(&mut s.context.auth, Arc::new(NoScopes));
    for (method, path, body, _) in endpoints(&playlist) {
        let answer = s.call(method.clone(), &path, body).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    s.context.auth = fake;
    // None of these did anything, and the owner can do it all.
    for (method, path, body, _) in endpoints(&playlist) {
        let answer = s.call(method.clone(), &path, body).await;
        assert!(
            answer.status.is_success(),
            "{method} {path}: {}",
            answer.status
        );
    }
}

/// With access to one's own team, but the id of something in another one.
#[tokio::test]
async fn data_of_another_team_does_not_exist() {
    let (s, playlist) = with_playlist().await;
    let other = s.other.id.0;
    let auth = format!("Test {other}");
    for (method, path, body, _) in endpoints(&playlist) {
        let answer = s.call_as(&auth, other, method.clone(), &path, body).await;
        let name = format!("{method} {path}");
        match path.as_str() {
            "" => assert_eq!(answer.json()["results"], json!([]), "{name}"),
            "/viewed" => assert_eq!(answer.status, StatusCode::NO_CONTENT, "{name}"),
            "/batch_check_exists" => {
                assert_eq!(answer.json(), json!({"results": {"s": false}}), "{name}");
            }
            "/live" => assert_eq!(answer.json(), json!({"count": 0}), "{name}"),
            "/properties?session_ids=%5B%22s%22%5D" => {
                assert_eq!(answer.json(), json!({"results": {}}), "{name}");
            }
            "/built_in_playlists" => {
                let lists = answer.json()["results"].as_array().unwrap().clone();
                let is_empty = |list: &Value| list["recording_count"] == 0;
                assert!(lists.iter().all(is_empty), "{name}");
            }
            "/built_in_playlists/history/recordings" => {
                assert_eq!(answer.json()["results"], json!([]), "{name}");
            }
            "/bulk_delete" => assert_eq!(answer.json(), json!({"deleted_count": 0}), "{name}"),
            "/playlists" => {
                let own = answer
                    .json()
                    .get("results")
                    .is_none_or(|results| results == &json!([]));
                assert!(own, "{name}");
            }
            _ => assert_eq!(answer.status, StatusCode::NOT_FOUND, "{name}"),
        }
    }
    let by_id = s
        .call_as(
            &auth,
            other,
            Method::GET,
            "?session_ids=%5B%22s%22%5D",
            None,
        )
        .await;
    assert_eq!(by_id.json()["results"], json!([]));
    assert_eq!(s.played("s").await.len(), 1);
    let items = s.get(&format!("/playlists/{playlist}/recordings")).await;
    assert_eq!(items["results"][0]["id"], "s");
}

#[tokio::test]
async fn odd_ids_do_not_exist() {
    let (s, playlist) = with_playlist().await;
    for id in ["%00", "a%00b", "%27", "%C3%A9%5C", "..%2F"] {
        for (method, path, body, _) in endpoints(id) {
            let path = path.replacen("/s", &format!("/{id}"), 1);
            // These have no id in the address.
            let without = [
                "",
                "/playlists",
                "/bulk_delete",
                "/viewed",
                "/batch_check_exists",
                "/live",
                "/properties?session_ids=%5B%22s%22%5D",
                "/built_in_playlists",
                "/built_in_playlists/history/recordings",
            ];
            if without.contains(&path.as_str()) {
                continue;
            }
            let answer = s.call(method.clone(), &path, body).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path}");
        }
        for method in [Method::PUT, Method::DELETE] {
            let path = format!("/playlists/{playlist}/recordings/{id}");
            let answer = s.call(method.clone(), &path, None).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{method} {path}");
        }
    }
}
