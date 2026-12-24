//! Members, levels, invites, projects and environments.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{As, PASSWORD, Server, link_token, login, random};

#[tokio::test]
async fn nobody_gets_above_their_level() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let path = |person: Uuid| format!("/api/organizations/{organization}/members/{person}/");
    // Who, whom, to which level, and the answer.
    for (who, whom, level, status) in [
        (&member, &member, 8, 403),
        (&member, &admin, 1, 403),
        (&admin, &admin, 15, 403),
        (&admin, &member, 15, 403),
        (&admin, &owner, 1, 403),
        (&admin, &member, 8, 200),
        (&admin, &member, 1, 200),
        (&owner, &admin, 15, 200),
        (&owner, &admin, 8, 200),
        (&owner, &owner, 8, 409),
    ] {
        let body = json!({ "level": level });
        let reply = server.call(&who.cookie, "PATCH", &path(whom.uuid), body);
        assert_eq!(reply.await.status, status, "{} to {level}", whom.uuid);
    }
    for (who, whom, status) in [
        (&member, &admin, 403),
        (&admin, &owner, 403),
        (&owner, &owner, 409),
        (&member, &member, 204),
        (&owner, &admin, 204),
    ] {
        let reply = server.call(&who.cookie, "DELETE", &path(whom.uuid), Value::Null);
        assert_eq!(reply.await.status, status);
    }
}

#[tokio::test]
async fn the_last_two_owners_at_the_same_time() {
    let server = Server::new(false).await;
    for method in ["DELETE", "PATCH"] {
        for _ in 0..10 {
            let organization = server.organization().await;
            let a = server.member(organization, 15).await;
            let b = server.member(organization, 15).await;
            let body = if method == "PATCH" {
                json!({ "level": 1 })
            } else {
                Value::Null
            };
            // Each one leaves, and each one removes the other.
            let me = format!("/api/organizations/{organization}/members/@me/");
            let other = format!("/api/organizations/{organization}/members/{}/", a.uuid);
            let replies = tokio::join!(
                server.call(&a.cookie, method, &me, body.clone()),
                server.call(&b.cookie, method, &me, body.clone()),
                server.call(&b.cookie, method, &other, body.clone()),
            );
            for reply in [&replies.0, &replies.1, &replies.2] {
                assert!(!reply.status.is_server_error(), "{}", reply.body);
            }
            let owners: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM organization_members WHERE organization_id = $1 AND level = 15",
            )
            .bind(organization)
            .fetch_one(&server.pool)
            .await
            .unwrap();
            assert_eq!(owners, 1);
        }
    }
}

#[tokio::test]
async fn invites() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let admin = server.member(organization, 8).await;
    let path = format!("/api/organizations/{organization}/invites/");
    let email = format!("{}@example.com", random());
    let invite = |who: &As, email: &str, level: i16| {
        let body = json!({ "target_email": email, "level": level });
        let (who, path, server) = (who.clone(), path.clone(), &server);
        async move { server.post(&who, &path, body).await }
    };
    invite(&admin.cookie, &email, 15).await.expect(403);
    let existing = invite(&admin.cookie, &owner.email.to_uppercase(), 1).await;
    assert_eq!(existing.expect(400).code(), "existing_member");

    // Admins do not see invites for owners.
    let high = invite(&owner.cookie, "boss@example.com", 15)
        .await
        .expect(201);
    let list = server.get(&admin.cookie, &path).await.expect(200).body;
    assert_eq!(list["count"], 0);
    let one = format!("{path}{}/", high.body["id"].as_str().unwrap());
    server
        .call(&admin.cookie, "DELETE", &one, Value::Null)
        .await
        .expect(404);

    // A second invite replaces the first one.
    let first = invite(&admin.cookie, &email, 1).await.expect(201);
    assert!(first.body["invite_link"].is_null(), "the mail has the link");
    assert_eq!(first.body["emailing_attempt_made"], true);
    let first = link_token(&server.mail_to(&email).await.text);
    invite(&admin.cookie, &email, 8).await.expect(201);
    let second = link_token(&server.mail_to(&email).await.text);
    let show = |token: &str| format!("/api/signup/{token}/");
    server.get(&As::Nobody, &show(&first)).await.expect(404);
    let info = server
        .get(&As::Nobody, &show(&second))
        .await
        .expect(200)
        .body;
    assert_eq!(info["target_email"], json!(email));
    assert_eq!(info["has_account"], false);

    server
        .post(&As::Nobody, &show(&second), json!({}))
        .await
        .expect(400);
    for weak in ["short", "password"] {
        let weak = json!({ "name": "New", "password": weak });
        let reply = server.post(&As::Nobody, &show(&second), weak).await;
        assert_eq!(reply.expect(400).body["attr"], "password");
    }
    let accept = json!({ "name": "New", "password": PASSWORD });
    let tries = (0..4).map(|_| server.post(&As::Nobody, &show(&second), accept.clone()));
    let replies = futures::future::join_all(tries).await;
    let mut statuses: Vec<_> = replies.iter().map(|reply| reply.status.as_u16()).collect();
    statuses.sort_unstable();
    assert_eq!(statuses[0], 201);
    assert!(
        statuses[1..]
            .iter()
            .all(|status| [400, 404].contains(status)),
        "{statuses:?}"
    );
    let cookie = replies.iter().find_map(|reply| reply.cookie()).unwrap();
    let me = server
        .get(&As::Cookie(cookie), "/api/users/@me/")
        .await
        .expect(200)
        .body;
    assert_eq!(me["is_email_verified"], true);
    assert_eq!(me["organization"]["id"], json!(organization));
    assert_eq!(me["organization"]["membership_level"], 8);
    server.get(&As::Nobody, &show(&second)).await.expect(404);
}

#[tokio::test]
async fn invites_without_mail() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let person = server.person().await;
    let path = format!("/api/organizations/{organization}/invites/");
    let link = async |email: &str| {
        let body = json!({ "target_email": email });
        let reply = server.post(&owner.cookie, &path, body).await.expect(201);
        link_token(reply.body["invite_link"].as_str().unwrap())
    };
    // Someone with an account signs in first, with the invited address.
    let token = format!("/api/signup/{}/", link(&person.email).await);
    let new = json!({ "password": PASSWORD });
    let reply = server
        .post(&As::Nobody, &token, new.clone())
        .await
        .expect(400);
    assert_eq!(reply.code(), "account_exists");
    let stranger = server.person().await;
    let reply = server
        .post(&stranger.cookie, &token, json!({}))
        .await
        .expect(400);
    assert_eq!(reply.code(), "invalid_recipient");
    let tries = (0..4).map(|_| server.post(&person.cookie, &token, json!({})));
    let replies = futures::future::join_all(tries).await;
    let joined = replies.iter().filter(|reply| reply.status == 201);
    assert_eq!(joined.count(), 1);

    // The admin saw this link, so it does not prove who reads the mail.
    let email = format!("{}@example.com", random());
    let token = format!("/api/signup/{}/", link(&email).await);
    server.post(&As::Nobody, &token, new).await.expect(201);
    let who = server.post(&As::Nobody, "/api/login/", login(&email, PASSWORD));
    let who = As::Cookie(who.await.expect(200).cookie().unwrap());
    let me = server.get(&who, "/api/users/@me/").await.body;
    assert_eq!(me["is_email_verified"], false);

    let token = format!("/api/signup/{}/", link("late@example.com").await);
    let expire = "UPDATE organization_invites SET expires_at = now() WHERE organization_id = $1";
    let expire = sqlx::query(expire).bind(organization);
    expire.execute(&server.pool).await.unwrap();
    server.get(&As::Nobody, &token).await.expect(404);
}

#[tokio::test]
async fn invites_end_with_the_power_of_their_sender() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let path = format!("/api/organizations/{organization}/invites/");
    for (method, body) in [("PATCH", json!({ "level": 1 })), ("DELETE", Value::Null)] {
        let admin = server.member(organization, 8).await;
        let invite = json!({ "target_email": format!("{}@example.com", random()), "level": 1 });
        let invite = server.post(&admin.cookie, &path, invite).await.expect(201);
        let token = link_token(invite.body["invite_link"].as_str().unwrap());
        let member = format!("/api/organizations/{organization}/members/{}/", admin.uuid);
        let reply = server.call(&owner.cookie, method, &member, body).await;
        assert!(reply.status.is_success());
        let show = format!("/api/signup/{token}/");
        server.get(&As::Nobody, &show).await.expect(404);
    }
}

#[tokio::test]
async fn reset_links_do_not_give_another_organisation_away() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let guest = server.member(organization, 1).await;
    server.join(server.organization().await, &guest, 1).await;
    let staff = server.member(organization, 1).await;
    sqlx::query("UPDATE users SET is_instance_admin = true WHERE id = $1")
        .bind(staff.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let ask = async |who: &As, whom: Uuid| {
        let path = format!("/api/organizations/{organization}/members/{whom}/password_reset/");
        server.post(who, &path, Value::Null).await.status.as_u16()
    };
    assert_eq!(ask(&admin.cookie, member.uuid).await, 200);
    assert_eq!(ask(&admin.cookie, owner.uuid).await, 403);
    assert_eq!(ask(&member.cookie, admin.uuid).await, 403);
    // Also a member elsewhere, or someone who manages the instance.
    assert_eq!(ask(&owner.cookie, guest.uuid).await, 403);
    assert_eq!(ask(&owner.cookie, staff.uuid).await, 403);
    let manager = "UPDATE users SET is_instance_admin = true WHERE id = $1";
    let manager = sqlx::query(manager).bind(owner.id);
    manager.execute(&server.pool).await.unwrap();
    assert_eq!(ask(&owner.cookie, guest.uuid).await, 403);
    assert_eq!(ask(&owner.cookie, staff.uuid).await, 200);
}

#[tokio::test]
async fn projects_and_environments() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let who = &owner.cookie;
    let new = json!({ "name": "Shop", "is_private": true });
    let project = server
        .post(who, "/api/projects/", new)
        .await
        .expect(201)
        .body;
    let id = &project["id"];
    assert_eq!(*id, project["environments"][0]["id"]);
    assert_eq!(project["organization_id"], json!(organization));
    let path = format!("/api/projects/{id}/");
    server.get(&member.cookie, &path).await.expect(404);
    let list = server.get(&member.cookie, "/api/projects/").await.body;
    assert_eq!(list["count"], 0);
    let public = json!({ "is_private": false });
    server.call(who, "PATCH", &path, public).await.expect(200);
    let seen = server.get(&member.cookie, &path).await.expect(200).body;
    assert_eq!(seen["effective_membership_level"], 1);

    let environments = format!("{path}environments/");
    let named = json!({ "name": "Staging" });
    let second = server
        .post(who, &environments, named)
        .await
        .expect(201)
        .body;
    assert_eq!(second["project_id"], *id);
    assert_ne!(second["api_token"], project["api_token"]);
    let paged = format!("{environments}?limit=1&offset=1");
    let paged = server.get(who, &paged).await.expect(200).body;
    assert_eq!(paged["results"][0]["id"], second["id"]);
    assert_eq!(paged["count"], 2);

    // Two at the same time: the first environment stays.
    let one = format!("/api/environments/{id}/");
    let two = format!("/api/environments/{}/", second["id"]);
    let (a, b) = tokio::join!(
        server.call(who, "DELETE", &one, Value::Null),
        server.call(who, "DELETE", &two, Value::Null),
    );
    // The first one, because dashboards belong to it, or because it is the only one by now.
    assert!([400, 409].contains(&a.status.as_u16()), "{}", a.body);
    b.expect(204);
    server.get(who, &one).await.expect(200);
    server
        .call(who, "DELETE", &path, Value::Null)
        .await
        .expect(204);
    server.get(who, &path).await.expect(404);

    let log = format!("/api/organizations/{organization}/activity_log/");
    let log = server.get(who, &log).await.expect(200).body;
    let actions = log["results"].as_array().unwrap().iter();
    let actions: Vec<_> = actions
        .map(|entry| format!("{} {}", entry["scope"], entry["activity"]).replace('"', ""))
        .collect();
    assert_eq!(
        actions,
        [
            "Project deleted",
            "Team deleted",
            "Team created",
            "Project updated",
            "Project created"
        ]
    );
    assert_eq!(log["results"][0]["user"]["uuid"], json!(owner.uuid));
}

#[tokio::test]
async fn environment_settings() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let path = format!("/api/environments/{}/", teams[0]);
    let change = json!({
        "name": "Live", "timezone": "Europe/Berlin", "week_start_day": 1, "anonymize_ips": true,
        "person_properties_current": false, "person_processing_opt_out": true,
        "cookieless_enabled": true, "drop_events_older_than_seconds": 3600,
        "event_retention_days": 400,
        "session_recording_opt_in": true, "replay_retention_days": 90,
        "test_account_filters": [{ "key": "email" }], "path_cleaning_filters": [{ "alias": "x", "regex": "\\d+" }],
        "app_urls": ["https://a.example"],
        "settings": { "autocapture_opt_out": true, "surveys_opt_in": true },
    });
    let patch = |body| server.call(&owner.cookie, "PATCH", &path, body);
    let reply = patch(change.clone()).await.expect(200).body;
    let stored = server.get(&owner.cookie, &path).await.expect(200).body;
    assert_eq!(reply, stored);
    for (name, value) in change.as_object().unwrap() {
        assert_eq!(stored[name], *value, "{name}");
    }
    // The filters often hold addresses of people, and all members can read the log.
    let logged: Value = sqlx::query_scalar(
        "SELECT detail->'changes' FROM activity_log WHERE team_id = $1 AND action = 'updated'",
    )
    .bind(teams[0])
    .fetch_one(&server.pool)
    .await
    .unwrap();
    let logged = logged.as_array().unwrap();
    assert!(logged.contains(&json!({ "field": "test_account_filters" })));
    assert!(logged.contains(&json!({ "field": "name", "before": "Env", "after": "Live" })));
    let clear = json!({
        "drop_events_older_than_seconds": null, "event_retention_days": null,
        "settings": { "surveys_opt_in": null }
    });
    let cleared = patch(clear).await.expect(200).body;
    assert!(cleared["drop_events_older_than_seconds"].is_null());
    assert!(cleared["event_retention_days"].is_null());
    assert_eq!(cleared["settings"], json!({ "autocapture_opt_out": true }));
    assert_eq!(cleared["name"], "Live");
}
