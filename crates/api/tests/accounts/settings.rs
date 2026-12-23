//! What an organisation lets its members do.

use app_core::auth::{Authorizer as _, Scope};
use app_core::error::ApiError;
use app_core::ids::TeamId;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{Person, Server, link_token, random};

async fn set(server: &Server, organization: Uuid, by: &Person, change: Value) {
    let path = format!("/api/organizations/{organization}/");
    let reply = server.call(&by.cookie, "PATCH", &path, change.clone());
    let body = reply.await.expect(200).body;
    for (name, value) in change.as_object().unwrap() {
        assert_eq!(body[name], *value, "{name}");
    }
}

#[tokio::test]
async fn members_make_projects_if_they_may() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let key = server.personal_key(member.id, &["*"], None, None).await;
    let path = format!("/api/organizations/{organization}/projects/");
    for private in [false, true] {
        let new = json!({ "name": "Shop", "is_private": private });
        for (who, path) in [
            (&member.cookie, path.as_str()),
            (&key, path.as_str()),
            (&member.cookie, "/api/projects/"),
        ] {
            let refused = server.post(who, path, new.clone()).await.expect(403);
            let detail = refused.body["detail"].as_str().unwrap();
            assert!(detail.starts_with("Only administrators can create projects"));
        }
        server
            .post(&admin.cookie, &path, new.clone())
            .await
            .expect(201);
        let on = json!({ "members_can_create_projects": true });
        set(&server, organization, &admin, on).await;
        let made = server.post(&member.cookie, &path, new).await.expect(201);
        assert_eq!(made.body["effective_membership_level"], 8);
        // Not more than their own project.
        let settings = format!("/api/organizations/{organization}/");
        let change = json!({ "members_can_invite": true });
        let refused = server.call(&member.cookie, "PATCH", &settings, change);
        refused.await.expect(403);
        let off = json!({ "members_can_create_projects": false });
        set(&server, organization, &admin, off).await;
    }
    let stranger_home = server.organization().await;
    let stranger = server.member(stranger_home, 15).await;
    let new = json!({ "name": "Shop" });
    server.post(&stranger.cookie, &path, new).await.expect(404);
}

#[tokio::test]
async fn members_invite_members_if_they_may() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let path = format!("/api/organizations/{organization}/invites/");
    let invite = |level: i16| {
        let address = format!("{}@example.com", random());
        json!({ "target_email": address, "level": level })
    };
    let refused = server.post(&member.cookie, &path, invite(1)).await;
    let refused = refused.expect(403);
    assert!(refused.body["detail"].as_str().unwrap().contains("invite"));
    server.get(&member.cookie, &path).await.expect(403);

    let on = json!({ "members_can_invite": true });
    set(&server, organization, &admin, on).await;
    let theirs = server
        .post(&admin.cookie, &path, invite(1))
        .await
        .expect(201);
    let own = server
        .post(&member.cookie, &path, invite(1))
        .await
        .expect(201);
    server
        .post(&member.cookie, &path, invite(8))
        .await
        .expect(403);
    // Only their own.
    let seen = server.get(&member.cookie, &path).await.expect(200);
    assert_eq!(seen.body["count"], 1);
    assert_eq!(seen.body["results"][0]["id"], own.body["id"]);
    let all = server.get(&admin.cookie, &path).await.expect(200);
    assert_eq!(all.body["count"], 2);
    let one = |id: &Value| format!("{path}{}/", id.as_str().unwrap());
    let delete = |id: &Value| server.call(&member.cookie, "DELETE", &one(id), Value::Null);
    delete(&theirs.body["id"]).await.expect(404);
    delete(&own.body["id"]).await.expect(204);

    // Without the right, or after leaving, their invites end.
    server
        .post(&member.cookie, &path, invite(1))
        .await
        .expect(201);
    let off = json!({ "members_can_invite": false });
    set(&server, organization, &admin, off).await;
    let all = server.get(&admin.cookie, &path).await.expect(200);
    assert_eq!(all.body["count"], 1, "that of the admin stays");
    let on = json!({ "members_can_invite": true });
    set(&server, organization, &admin, on).await;
    server
        .post(&member.cookie, &path, invite(1))
        .await
        .expect(201);
    let leave = format!("/api/organizations/{organization}/members/@me/");
    let left = server.call(&member.cookie, "DELETE", &leave, Value::Null);
    left.await.expect(204);
    let all = server.get(&admin.cookie, &path).await.expect(200);
    assert_eq!(all.body["count"], 1);
}

#[tokio::test]
async fn members_do_not_end_invites_of_others() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let on = json!({ "members_can_invite": true });
    set(&server, organization, &admin, on).await;
    let path = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": format!("{}@example.com", random()) });
    let first = server.post(&admin.cookie, &path, invite.clone()).await;
    let first = first.expect(201).body["id"].clone();
    let refused = server.post(&member.cookie, &path, invite.clone()).await;
    refused.expect(409);
    let all = server.get(&admin.cookie, &path).await.expect(200);
    assert_eq!(all.body["results"][0]["id"], first);
    // An admin replaces it, and a member one of their own.
    server.post(&admin.cookie, &path, invite).await.expect(201);
    let own = json!({ "target_email": format!("{}@example.com", random()) });
    for _ in 0..2 {
        let again = server.post(&member.cookie, &path, own.clone()).await;
        again.expect(201);
    }
    let all = server.get(&admin.cookie, &path).await.expect(200);
    assert_eq!(all.body["count"], 2);
}

#[tokio::test]
async fn an_address_of_the_own_domains_is_proven_by_mail() {
    for has_mail in [true, false] {
        let server = Server::new(has_mail).await;
        let organization = server.organization().await;
        let admin = server.member(organization, 8).await;
        let path = format!("/api/organizations/{organization}/invites/");
        let invite = || {
            let address = format!("{}@example.com", random());
            json!({ "target_email": address, "send_email": false })
        };
        server
            .post(&admin.cookie, &path, invite())
            .await
            .expect(201);
        let limit = json!({ "allowed_domains": ["example.com"] });
        set(&server, organization, &admin, limit).await;
        let reply = server.post(&admin.cookie, &path, invite()).await;
        if has_mail {
            assert_eq!(reply.expect(400).body["attr"], "send_email");
        } else {
            reply.expect(201);
        }
    }
}

#[tokio::test]
async fn keys_of_members_can_be_refused() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    // Another organisation of the same person is not concerned.
    let elsewhere = server.organization().await;
    server.join(elsewhere, &member, 1).await;
    let (_, free) = server.project(elsewhere, false, 1).await;
    let key = server.personal_key(member.id, &["*"], None, None).await;
    let of_admin = server.personal_key(admin.id, &["*"], None, None).await;
    let of_team = server.team_key(teams[0], &["insight:read"]).await;
    let off = json!({ "members_can_use_personal_api_keys": false });
    set(&server, organization, &admin, off).await;

    for path in [
        format!("/api/organizations/{organization}/"),
        format!("/api/environments/{}/", teams[0]),
    ] {
        let refused = server.get(&key, &path).await.expect(403);
        let detail = refused.body["detail"].as_str().unwrap();
        assert!(detail.contains("personal API keys"), "{detail}");
        server.get(&member.cookie, &path).await.expect(200);
        server.get(&of_admin, &path).await.expect(200);
    }
    let projects = server.get(&key, "/api/projects/").await.expect(200);
    let ids: Vec<&Value> = projects.body["results"]
        .as_array()
        .unwrap()
        .iter()
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0]["organization_id"], elsewhere.to_string());

    let auth = &server.accounts;
    let read = Scope::read("insight");
    let team = TeamId(teams[0]);
    let refused = auth.team(&key.headers(), team, read).await;
    assert!(matches!(refused, Err(ApiError::Refused(_))));
    auth.team(&key.headers(), TeamId(free[0]), read)
        .await
        .unwrap();
    auth.team(&of_team.headers(), team, read).await.unwrap();
    // As in PostHog: a server that reads flags goes on.
    let token = server.token(teams[0]).await;
    let headers = key.headers();
    let flags = auth.sdk(&headers, Some(&token), Scope::read("feature_flag"));
    flags.await.unwrap();
    let other = auth.sdk(&headers, Some(&token), read).await;
    assert!(matches!(other, Err(ApiError::Refused(_))));
}

#[tokio::test]
async fn members_do_not_see_each_other() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (project, _) = server.project(organization, true, 1).await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let colleague = server.member(organization, 1).await;
    let hidden = server.member(organization, 1).await;
    for person in [&member, &colleague] {
        server
            .project_member(organization, project, person.id, false)
            .await;
    }
    let path = format!("/api/organizations/{organization}/members/");
    let seen = async |who: &Person| {
        let reply = server.get(&who.cookie, &path).await.expect(200);
        let list = reply.body["results"].as_array().unwrap().clone();
        let mut ids: Vec<i64> = list
            .iter()
            .map(|m| m["user_id"].as_i64().unwrap())
            .collect();
        ids.sort_unstable();
        ids
    };
    let everybody = [admin.id, member.id, colleague.id, hidden.id];
    assert_eq!(seen(&member).await, everybody);
    let off = json!({ "members_can_see_org_members": false });
    set(&server, organization, &admin, off).await;
    assert_eq!(seen(&member).await, [member.id, colleague.id]);
    assert_eq!(seen(&hidden).await, [hidden.id]);
    assert_eq!(seen(&admin).await, everybody);
}

#[tokio::test]
async fn only_some_domains_get_in() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let admin = server.member(organization, 8).await;
    let outside = server.member(organization, 15).await;
    sqlx::query("UPDATE users SET email = $2 WHERE id = $1")
        .bind(outside.id)
        .bind(format!("{}@Mail.Example.com", random()))
        .execute(&server.pool)
        .await
        .unwrap();
    let path = format!("/api/organizations/{organization}/");
    let invites = format!("{path}invites/");
    let environment = format!("/api/environments/{}/", teams[0]);
    let late = format!("{}@example.org", random());
    let invite = json!({ "target_email": late });
    server
        .post(&admin.cookie, &invites, invite)
        .await
        .expect(201);
    let link = link_token(&server.mail_to(&late).await.text);

    // Not without their own.
    for bad in [
        json!(["example.org"]),
        json!(["nonsense"]),
        json!("example.com"),
    ] {
        let change = json!({ "allowed_domains": bad });
        server
            .call(&admin.cookie, "PATCH", &path, change)
            .await
            .expect(400);
    }
    let only = json!({ "allowed_domains": ["example.com"] });
    set(&server, organization, &admin, only).await;

    server.get(&admin.cookie, &environment).await.expect(200);
    let key = server.personal_key(outside.id, &["*"], None, None).await;
    for who in [&outside.cookie, &key] {
        for path in [&path, &environment] {
            let refused = server.get(who, path).await.expect(403);
            let detail = refused.body["detail"].as_str().unwrap();
            assert!(detail.contains("own domains"), "{detail}");
        }
        let me = server.get(who, "/api/users/@me/").await.expect(200).body;
        assert!(me["organization"].is_null() && me["team"].is_null());
        assert!(
            me["organization_refusal"]
                .as_str()
                .unwrap()
                .contains("domains")
        );
    }
    let other = json!({ "target_email": format!("{}@example.org", random()) });
    let refused = server
        .post(&admin.cookie, &invites, other)
        .await
        .expect(400);
    assert_eq!(refused.body["attr"], "target_email");
    let accept = format!("/api/signup/{link}/");
    let join = json!({ "name": "New", "password": "a long new sentence 7" });
    let nobody = crate::support::As::Nobody;
    server
        .post(&nobody, &accept, join.clone())
        .await
        .expect(403);

    set(
        &server,
        organization,
        &admin,
        json!({ "allowed_domains": [] }),
    )
    .await;
    server.get(&outside.cookie, &environment).await.expect(200);
    server.post(&nobody, &accept, join).await.expect(201);
}

/// A key that was stolen must not open the organisation.
#[tokio::test]
async fn the_settings_need_a_session() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let key = server.personal_key(owner.id, &["*"], None, None).await;
    let path = format!("/api/organizations/{organization}/");
    for change in [
        json!({ "members_can_create_projects": true }),
        json!({ "members_can_invite": true }),
        json!({ "members_can_use_personal_api_keys": true }),
        json!({ "members_can_see_org_members": true }),
        json!({ "allow_publicly_shared_resources": true }),
        json!({ "allowed_domains": [] }),
    ] {
        server
            .call(&key, "PATCH", &path, change.clone())
            .await
            .expect(403);
        set(&server, organization, &owner, change).await;
    }
}

/// The web app starts new insights with it, so it is where the app finds its projects.
#[tokio::test]
async fn whether_new_insights_leave_out_test_users() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let admin = server.member(organization, 8).await;
    let path = format!("/api/organizations/{organization}/projects/");
    let made = server.post(&admin.cookie, &path, json!({ "name": "Shop" }));
    let id = made.await.expect(201).body["id"].as_i64().unwrap();
    let path = format!("/api/environments/{id}/");
    let usual = async || {
        let me = server.get(&admin.cookie, "/api/users/@me/").await;
        let teams = me.expect(200).body["organization"]["teams"].clone();
        let mut teams = teams.as_array().unwrap().iter();
        let team = teams.find(|team| team["id"] == id).unwrap();
        team["test_account_filters_default_checked"].clone()
    };
    assert_eq!(usual().await, false);
    for (value, expected) in [
        (json!(true), true),
        (json!(false), false),
        (Value::Null, false),
    ] {
        let change = json!({ "settings": { "test_account_filters_default_checked": value } });
        let changed = server.call(&admin.cookie, "PATCH", &path, change).await;
        changed.expect(200);
        assert_eq!(usual().await, expected);
    }
    let wrong = json!({ "settings": { "test_account_filters_default_checked": "yes" } });
    let refused = server.call(&admin.cookie, "PATCH", &path, wrong).await;
    refused.expect(400);
}
