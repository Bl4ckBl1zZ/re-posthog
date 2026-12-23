//! `TeamDirectory`.

use std::sync::Arc;

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::TeamDirectory as _;
use serde_json::{Value, json};

use crate::support::Server;

#[tokio::test]
async fn finds_teams_and_shows_changes() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (project, teams) = server.project(organization, false, 1).await;
    let (id, token) = (TeamId(teams[0]), server.token(teams[0]).await);
    let directory = &server.accounts;
    let team = directory.by_token(&token).await.unwrap().unwrap();
    assert_eq!((team.id, team.project_id.0), (id, project));
    assert_eq!(team.organization_id, organization);
    assert_eq!(directory.by_id(id).await.unwrap().unwrap().api_token, token);
    for unknown in ["", "phc_unknown", "nul\0", &"x".repeat(100_000)] {
        assert!(directory.by_token(unknown).await.unwrap().is_none());
    }
    assert!(directory.by_id(TeamId(-1)).await.unwrap().is_none());

    // A change over the API shows at once.
    let path = format!("/api/environments/{id}/");
    let change = json!({ "anonymize_ips": true, "drop_events_older_than_seconds": 86400 });
    server
        .call(&owner.cookie, "PATCH", &path, change)
        .await
        .expect(200);
    let team = directory.by_token(&token).await.unwrap().unwrap();
    assert!(team.anonymize_ips);
    assert_eq!(team.drop_events_older_than_seconds, Some(86400));
    let reset = format!("{path}reset_token/");
    let reset = server
        .call(&owner.cookie, "PATCH", &reset, Value::Null)
        .await;
    let new = reset.expect(200).body["api_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(directory.by_token(&token).await.unwrap().is_none());
    assert_eq!(directory.by_token(&new).await.unwrap().unwrap().id, id);

    // One from elsewhere, also for a token that was unknown, within seconds.
    let later = format!("{new}later");
    assert!(directory.by_token(&later).await.unwrap().is_none());
    let change =
        sqlx::query("UPDATE teams SET api_token = $2, timezone = 'Asia/Tokyo' WHERE id = $1");
    let change = change.bind(id).bind(&later);
    change.execute(&server.pool).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    let team = directory.by_token(&later).await.unwrap().unwrap();
    assert_eq!(team.timezone, "Asia/Tokyo");
    assert!(directory.by_token(&new).await.unwrap().is_none());

    let project = format!("/api/projects/{project}/");
    server
        .call(&owner.cookie, "DELETE", &project, Value::Null)
        .await
        .expect(204);
    assert!(directory.by_token(&later).await.unwrap().is_none());
    assert!(directory.by_id(id).await.unwrap().is_none());
}

#[tokio::test]
async fn an_unreachable_database_is_an_error() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let token = server.token(teams[0]).await;
    server.pool.close().await;
    let error = server.accounts.by_token(&token).await;
    assert!(matches!(error, Err(ApiError::Unavailable(_))));
    let error = server.accounts.by_id(TeamId(teams[0])).await;
    assert!(matches!(error, Err(ApiError::Unavailable(_))));
}

#[tokio::test]
async fn requests_at_the_same_time_share_one_query() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let token = server.token(teams[0]).await;
    let lookups = (0..1000).map(|_| server.accounts.by_token(&token));
    let found = futures::future::join_all(lookups).await;
    let found: Vec<_> = found
        .into_iter()
        .map(|team| team.unwrap().unwrap())
        .collect();
    assert_eq!(found[0].id.0, teams[0]);
    // Each query would make its own.
    assert!(found.iter().all(|team| Arc::ptr_eq(team, &found[0])));
}

/// Only ingestion sets it.
#[tokio::test]
async fn whether_an_environment_has_events() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 2).await;
    let path = |team: i64| format!("/api/environments/{team}/");
    let patch = |body| server.call(&owner.cookie, "PATCH", &path(teams[0]), body);

    let nested = json!({ "settings": { "ingested_event": true } });
    let refused = patch(nested).await.expect(400);
    assert_eq!(refused.body["attr"], "settings");
    let ignored = json!({ "name": "x", "ingested_event": true });
    let unchanged = patch(ignored).await.expect(200);
    assert_eq!(unchanged.body["ingested_event"], false);

    sqlx::query("UPDATE teams SET ingested_event = true WHERE id = $1")
        .bind(teams[0])
        .execute(&server.pool)
        .await
        .unwrap();
    for (team, expected) in [(teams[0], true), (teams[1], false)] {
        let reply = server.get(&owner.cookie, &path(team)).await.expect(200);
        assert_eq!(reply.body["ingested_event"], expected);
    }
    // A change of something else keeps it.
    let kept = patch(json!({ "name": "y" })).await.expect(200);
    assert_eq!(kept.body["ingested_event"], true);
}
