//! Pictures, many invites at once, the filters of the activity log, moving a project, and
//! what an administrator sees of a member.

use serde_json::{Value, json};

use crate::support::{As, PASSWORD, Server, link_token, random};

#[tokio::test]
async fn pictures_are_seen_by_colleagues_only() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let ann = server.member(organization, 1).await;
    let ben = server.member(organization, 1).await;
    let stranger = server.organization().await;
    let stranger = server.member(stranger, 15).await;
    let path = "/api/users/@me/picture/";
    server.get(&ann.cookie, path).await.expect(404);
    let new = json!({ "data": "iVBORw0KGgo=" });
    let new = server.call(&ann.cookie, "PUT", path, new).await.expect(200);
    assert!(new.body["picture"].is_i64());
    let theirs = format!("/api/users/{}/picture/", ann.uuid);
    let seen = server.get(&ben.cookie, &theirs).await.expect(200);
    assert_eq!(seen.headers["content-type"], "image/png");
    assert_eq!(seen.headers["x-content-type-options"], "nosniff");
    server.get(&stranger.cookie, &theirs).await.expect(404);
    let me = server.get(&ann.cookie, "/api/users/@me/").await.expect(200);
    assert_eq!(me.body["picture"], new.body["picture"]);
    let members = format!("/api/organizations/{organization}/members/");
    let members = server.get(&ben.cookie, &members).await.expect(200).body;
    let all = members["results"].as_array().unwrap();
    let found = all
        .iter()
        .find(|one| one["user"]["uuid"] == json!(ann.uuid));
    assert_eq!(found.unwrap()["user"]["picture"], new.body["picture"]);
    let gone = server.call(&ann.cookie, "DELETE", path, Value::Null).await;
    gone.expect(204);
    server.get(&ben.cookie, &theirs).await.expect(404);
}

#[tokio::test]
async fn many_are_invited_at_once_with_projects() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (project, _) = server.project(organization, true, 1).await;
    let (hidden, _) = server.project(organization, true, 1).await;
    let path = format!("/api/organizations/{organization}/invites/bulk/");
    let [one, two] = [random(), random()].map(|name| format!("{name}@example.com"));
    let body = json!({
        "invites": [
            { "target_email": one, "name": "Kim",
              "projects": [{ "id": project, "is_admin": true }] },
            { "target_email": two, "level": 8 },
        ],
        "message": "Welcome!\nSee you.",
    });
    let made = server
        .post(&owner.cookie, &path, body)
        .await
        .expect(201)
        .body;
    assert_eq!(made[0]["target_email"], json!(one));
    assert_eq!(made[1]["level"], 8);
    // Who has the link has shown that the address is theirs, so nobody else sees it.
    assert!(made[0]["invite_link"].is_null());
    let mail = server.mail_to(&one).await;
    assert!(
        mail.text
            .starts_with("Hello Kim,\n\nSomebody invites you to join Acme.")
    );
    assert!(mail.text.contains("Welcome!\nSee you."));

    // All or none.
    let member = json!({ "invites": [
        { "target_email": format!("{}@example.com", random()) },
        { "target_email": owner.email },
    ] });
    let refused = server.post(&owner.cookie, &path, member).await.expect(400);
    assert_eq!(refused.body["attr"], "invites.1.target_email");
    let list = format!("/api/organizations/{organization}/invites/");
    let open = server.get(&owner.cookie, &list).await.expect(200).body;
    assert_eq!(open["count"], 2);

    let accept = json!({ "password": PASSWORD });
    let accept = |mail: &str| {
        let path = format!("/api/signup/{}/", link_token(mail));
        server.post(&As::Nobody, &path, accept.clone())
    };
    let kim = accept(&mail.text).await.expect(201).cookie().unwrap();
    let kim = As::Cookie(kim);
    let theirs = server.get(&kim, "/api/projects/").await.expect(200).body;
    assert_eq!(theirs["count"], 1);
    assert_eq!(theirs["results"][0]["id"], json!(project));
    assert_eq!(theirs["results"][0]["effective_membership_level"], 8);
    server
        .get(&kim, &format!("/api/projects/{hidden}/"))
        .await
        .expect(404);
}

/// Somebody who loses the project before the invite is accepted does not give it away.
#[tokio::test]
async fn an_invite_gives_no_more_than_who_sent_it_has() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let sender = server.member(organization, 1).await;
    let (project, _) = server.project(organization, true, 1).await;
    server
        .project_member(organization, project, sender.id, false)
        .await;
    let run = async |query: &'static str| {
        let query = sqlx::query(query).bind(organization);
        query.execute(&server.pool).await.unwrap();
    };
    run("UPDATE organizations SET members_can_invite = true WHERE id = $1").await;
    let path = format!("/api/organizations/{organization}/invites/");
    let email = format!("{}@example.com", random());
    let body = json!({ "target_email": email, "projects": [{ "id": project }] });
    let refused = server.post(&sender.cookie, &path, body.clone()).await;
    assert_eq!(refused.expect(400).body["attr"], "projects");
    run("UPDATE project_members SET is_admin = true WHERE organization_id = $1").await;
    let made = server.post(&sender.cookie, &path, body).await.expect(201);
    let link = made.body["invite_link"].as_str().unwrap().to_owned();
    run("UPDATE project_members SET is_admin = false WHERE organization_id = $1").await;
    let accept = format!("/api/signup/{}/", link_token(&link));
    let accept = server.post(&As::Nobody, &accept, json!({ "password": PASSWORD }));
    let new = As::Cookie(accept.await.expect(201).cookie().unwrap());
    let theirs = server.get(&new, "/api/projects/").await.expect(200).body;
    assert_eq!(theirs["count"], 0);
}

#[tokio::test]
async fn links_are_shown_again_and_mails_sent_again() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let path = format!("/api/organizations/{organization}/invites/");
    let email = format!("{}@example.com", random());
    let body = json!({ "target_email": email, "send_email": false });
    let made = server
        .post(&owner.cookie, &path, body)
        .await
        .expect(201)
        .body;
    let link = made["invite_link"].as_str().unwrap();
    let open = server.get(&owner.cookie, &path).await.expect(200).body;
    assert_eq!(open["results"][0]["invite_link"], link);
    // A key that was stolen must not lead to an account.
    let key = server.personal_key(owner.id, &["*"], None, None).await;
    let open = server.get(&key, &path).await.expect(200).body;
    assert!(open["results"][0]["invite_link"].is_null());

    let again = format!("{path}{}/resend/", made["id"].as_str().unwrap());
    let sent = server.post(&owner.cookie, &again, Value::Null).await;
    let sent = sent.expect(200).body;
    assert_eq!(sent["emailing_attempt_made"], true);
    assert!(sent["invite_link"].is_null());
    let old = format!("/api/signup/{}/", link_token(link));
    server.get(&As::Nobody, &old).await.expect(404);
    let mail = server.mail_to(&email).await;
    let new = format!("/api/signup/{}/", link_token(&mail.text));
    server.get(&As::Nobody, &new).await.expect(200);
    // Members only send their own.
    let member = server.member(organization, 1).await;
    let refused = server.post(&member.cookie, &again, Value::Null).await;
    refused.expect(403);
}

#[tokio::test]
async fn members_hear_of_a_new_one_only_if_they_want_to() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    // The first who would get one, but the mail server refuses the address.
    let broken = server.member(organization, 15).await;
    sqlx::query("UPDATE users SET email = 'broken-' || email WHERE id = $1")
        .bind(broken.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let owner = server.member(organization, 15).await;
    let quiet = server.member(organization, 8).await;
    let unproven = server.member(organization, 8).await;
    let other = server.member(organization, 8).await;
    sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = ANY($1)")
        .bind([broken.id, owner.id, quiet.id, other.id])
        .execute(&server.pool)
        .await
        .unwrap();
    let elsewhere = server.organization().await;
    for (who, wanted) in [
        (&broken, organization),
        (&owner, organization),
        (&unproven, organization),
        (&other, elsewhere),
    ] {
        let on = json!({ "settings": { "notifications": { "member_joined": [wanted] } } });
        let on = server.call(&who.cookie, "PATCH", "/api/users/@me/", on);
        on.await.expect(200);
    }
    let path = format!("/api/organizations/{organization}/invites/");
    let email = format!("{}@example.com", random());
    let body = json!({ "target_email": email });
    server.post(&owner.cookie, &path, body).await.expect(201);
    let token = link_token(&server.mail_to(&email).await.text);
    let accept = json!({ "password": PASSWORD, "name": "Kim" });
    let accept = server.post(&As::Nobody, &format!("/api/signup/{token}/"), accept);
    accept.await.expect(201);
    let mail = server.mail_to(&owner.email).await;
    assert_eq!(mail.subject, format!("Kim ({email}) joined Acme"));
    for silent in [&quiet, &unproven, &other] {
        assert!(server.mails_to(&silent.email).is_empty());
    }
}

#[tokio::test]
async fn the_log_is_filtered_and_exported() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let other = server.member(organization, 8).await;
    let (project, teams) = server.project(organization, false, 1).await;
    let environment = format!("/api/environments/{}/", teams[0]);
    sqlx::query(
        "INSERT INTO activity_log (organization_id, team_id, scope, item_id, action, detail,
             created_at)
         VALUES ($1, $2, 'FeatureFlag', '7', 'updated', '{\"name\": \"=sale\"}',
             now() - interval '40 days')",
    )
    .bind(organization)
    .bind(teams[0])
    .execute(&server.pool)
    .await
    .unwrap();
    for (who, body) in [
        (&owner, json!({ "timezone": "Europe/Berlin" })),
        (
            &other,
            json!({ "settings": { "surveys_opt_in": true, "slack_incoming_webhook": "x" } }),
        ),
        // Nothing changes, so there is nothing to tell.
        (&other, json!({ "timezone": "Europe/Berlin" })),
    ] {
        let changed = server.call(&who.cookie, "PATCH", &environment, body);
        changed.await.expect(200);
    }
    let path = format!("/api/projects/{project}/activity_log/");
    let entries = async |query: &str| {
        let reply = server.get(&owner.cookie, &format!("{path}?{query}")).await;
        let body = reply.expect(200).body;
        body["results"].as_array().unwrap().clone()
    };
    let all = entries("").await;
    assert_eq!(all.len(), 3);
    let zone = json!([{ "field": "timezone", "before": "UTC", "after": "Europe/Berlin" }]);
    assert_eq!(all[1]["detail"]["changes"], zone);
    // An address of a webhook is a secret, so there is only the name.
    assert_eq!(
        all[0]["detail"]["changes"],
        json!([
            { "field": "slack_incoming_webhook" },
            { "field": "surveys_opt_in", "before": null, "after": true },
        ])
    );
    let flag = &all[2];
    assert_eq!(
        (&flag["is_system"], &flag["user"]),
        (&json!(true), &Value::Null)
    );
    for (query, expected) in [
        ("scope=FeatureFlag,Insight".to_owned(), 1),
        ("scope=Insight".to_owned(), 0),
        (format!("user={}", other.uuid), 1),
        (format!("user={},{}", other.uuid, owner.uuid), 2),
        ("is_system=true".to_owned(), 1),
        ("is_system=false".to_owned(), 2),
        ("activity=updated".to_owned(), 3),
        ("activity=created".to_owned(), 0),
        ("field=timezone".to_owned(), 1),
        ("search=berlin".to_owned(), 1),
        ("search=%25".to_owned(), 0),
        ("item_ids=7,8".to_owned(), 1),
        ("date_from=-7d".to_owned(), 2),
        ("date_to=-30d".to_owned(), 1),
        (format!("teams={}", teams[0]), 3),
        ("teams=1".to_owned(), 0),
        ("limit=1".to_owned(), 1),
    ] {
        assert_eq!(entries(&query).await.len(), expected, "{query}");
    }
    for bad in ["user=x", "date_from=soon", "timezone=Mars", "teams=a"] {
        let reply = server.get(&owner.cookie, &format!("{path}?{bad}")).await;
        reply.expect(400);
    }

    let request = server.request(
        &owner.cookie,
        "GET",
        &format!("{path}export/?scope=FeatureFlag"),
    );
    let response = tower::ServiceExt::oneshot(server.router.clone(), request)
        .await
        .unwrap();
    assert_eq!(
        response.headers()["content-type"],
        "text/csv; charset=utf-8"
    );
    let file = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap();
    let file = String::from_utf8(file.to_bytes().to_vec()).unwrap();
    let lines: Vec<&str> = file.lines().collect();
    assert_eq!(lines.len(), 2);
    // A spreadsheet does not run what somebody has typed as a name.
    assert!(
        lines[1].contains(",System,,updated,FeatureFlag,7,'=sale,"),
        "{}",
        lines[1]
    );
}

#[tokio::test]
async fn a_project_moves_to_another_organisation() {
    let server = Server::new(false).await;
    let (from, to) = (server.organization().await, server.organization().await);
    let owner = server.member(from, 15).await;
    server.join(to, &owner, 8).await;
    let both = server.member(from, 1).await;
    server.join(to, &both, 1).await;
    let left = server.member(from, 1).await;
    let (project, teams) = server.project(from, true, 1).await;
    for person in [&both, &left] {
        server.project_member(from, project, person.id, true).await;
    }
    let path = format!("/api/projects/{project}/");
    let environment = format!("/api/environments/{}/", teams[0]);
    let named = json!({ "name": "Live" });
    let named = server.call(&owner.cookie, "PATCH", &environment, named);
    named.await.expect(200);
    let body = json!({ "organization_id": to });
    let go = format!("{path}move/");
    // An admin of the project alone may not.
    server
        .post(&both.cookie, &go, body.clone())
        .await
        .expect(403);
    let moved = server.post(&owner.cookie, &go, body.clone()).await;
    let moved = moved.expect(200).body;
    assert_eq!(moved["organization_id"], json!(to));
    server.post(&owner.cookie, &go, body).await.expect(400);
    let seen = server.get(&both.cookie, &path).await.expect(200).body;
    assert_eq!(seen["effective_membership_level"], 8);
    server.get(&left.cookie, &path).await.expect(404);
    // The history goes along.
    let log = format!("{path}activity_log/");
    let log = server.get(&both.cookie, &log).await.expect(200).body;
    assert_eq!(log["results"][0]["detail"]["name"], "Live");
}

#[tokio::test]
async fn what_belongs_to_a_member() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let (project, teams) = server.project(organization, true, 1).await;
    server
        .project_member(organization, project, member.id, true)
        .await;
    server.personal_key(member.id, &["*"], None, None).await;
    let elsewhere = [server.organization().await];
    let key = server.personal_key(member.id, &["*"], None, Some(&elsewhere));
    key.await;
    sqlx::query(
        "WITH insight AS (
             INSERT INTO insights (team_id, short_id, name, query)
             VALUES ($1, 'abc', 'Sales', '{}') RETURNING id)
         INSERT INTO shared_links (token, team_id, insight_id, created_by)
         SELECT gen_random_uuid()::text, $1, id, $2 FROM insight",
    )
    .bind(teams[0])
    .bind(member.id)
    .execute(&server.pool)
    .await
    .unwrap();
    let base = format!("/api/organizations/{organization}");
    let path = format!("{base}/members/{}/belongings/", member.uuid);
    let found = server.get(&owner.cookie, &path).await.expect(200).body;
    let shared = &found["shared"][0];
    assert_eq!(
        (&shared["name"], &shared["item_id"]),
        (&json!("Sales"), &json!("abc"))
    );
    assert_eq!(found["subscriptions"], json!([]));
    assert_eq!(found["api_keys"].as_array().unwrap().len(), 1);
    let own = format!("{base}/members/@me/belongings/");
    server.get(&member.cookie, &own).await.expect(200);

    let access = format!("{base}/project_members/");
    let access = server.get(&owner.cookie, &access).await.expect(200).body;
    let expected = json!([{ "project_id": project, "user": member.uuid, "is_admin": true }]);
    assert_eq!(access["results"], expected);
}

#[tokio::test]
async fn the_filter_of_all_insights_is_switched() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    for query in [
        r#"{"kind": "InsightVizNode", "source": {"kind": "TrendsQuery"}}"#,
        r#"{"kind": "InsightVizNode",
            "source": {"kind": "FunnelsQuery", "filterTestAccounts": true}}"#,
        r#"{"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery"}}"#,
    ] {
        sqlx::query(
            "INSERT INTO insights (team_id, short_id, query)
             VALUES ($1, gen_random_uuid()::text, $2::text::jsonb)",
        )
        .bind(teams[0])
        .bind(query)
        .execute(&server.pool)
        .await
        .unwrap();
    }
    let path = format!("/api/environments/{}/apply_test_account_filter/", teams[0]);
    for (enabled, changed) in [(true, 1), (true, 0), (false, 2)] {
        let reply = server
            .post(&owner.cookie, &path, json!({ "enabled": enabled }))
            .await;
        assert_eq!(reply.expect(200).body["changed"], changed);
    }
}

#[tokio::test]
async fn a_server_key_is_changed_and_renewed() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let path = format!("/api/environments/{}/project_secret_api_keys/", teams[0]);
    let made = server
        .post(&owner.cookie, &path, json!({ "label": "a" }))
        .await;
    let made = made.expect(201).body;
    let one = format!("{path}{}/", made["id"].as_str().unwrap());
    let change = json!({ "label": "b", "scopes": ["logs:read"] });
    let changed = server.call(&owner.cookie, "PATCH", &one, change).await;
    let changed = changed.expect(200).body;
    assert_eq!(
        (&changed["label"], &changed["value"]),
        (&json!("b"), &Value::Null)
    );
    assert_eq!(changed["mask_value"], made["mask_value"]);
    let new = server
        .post(&owner.cookie, &format!("{one}roll/"), Value::Null)
        .await;
    let new = new.expect(200).body;
    assert_eq!(new["scopes"], json!(["logs:read"]));
    assert_ne!(new["value"], made["value"]);
    let logs = format!("/api/projects/{}/logs/views", teams[0]);
    let ask = |key: &Value| {
        let key = As::Key(key["value"].as_str().unwrap().into());
        server.get(&key, &logs)
    };
    assert_eq!(ask(&made).await.status, 401);
    assert_ne!(ask(&new).await.status, 401);
    // Who made it, and when it got its new value.
    assert_eq!(made["created_by"]["uuid"], json!(owner.uuid));
    assert_eq!(new["created_by"], made["created_by"]);
    assert_eq!(made["last_rolled_at"], Value::Null);
    assert!(new["last_rolled_at"].is_string());

    // It ends by itself, and is still in the list.
    let soon = json!({ "expires_at": "2999-01-01T00:00:00Z" });
    let changed = server.call(&owner.cookie, "PATCH", &one, soon).await;
    let changed = changed.expect(200).body;
    assert_eq!(changed["expires_at"], "2999-01-01T00:00:00Z");
    assert_eq!(changed["label"], "b");
    assert_ne!(ask(&new).await.status, 401);
    let past = json!({ "label": "c", "expires_at": "2020-01-01T00:00:00Z" });
    let refused = server.call(&owner.cookie, "PATCH", &one, past.clone());
    assert_eq!(refused.await.expect(400).body["attr"], "expires_at");
    let refused = server.post(&owner.cookie, &path, past).await.expect(400);
    assert_eq!(refused.body["attr"], "expires_at");
    sqlx::query("UPDATE team_secret_keys SET expires_at = now() - interval '1 second' WHERE id = $1::text::uuid")
        .bind(made["id"].as_str().unwrap())
        .execute(&server.pool)
        .await
        .unwrap();
    assert_eq!(ask(&new).await.status, 401);
    let list = server.get(&owner.cookie, &path).await.expect(200).body;
    let row = list.as_array().unwrap().iter();
    let row = row.filter(|row| row["id"] == made["id"]);
    assert_eq!(row.count(), 1);
    // Another change leaves the end as it is, and null takes it away.
    let label = json!({ "label": "d" });
    let changed = server.call(&owner.cookie, "PATCH", &one, label).await;
    assert!(changed.expect(200).body["expires_at"].is_string());
    let never = json!({ "expires_at": null });
    let changed = server.call(&owner.cookie, "PATCH", &one, never).await;
    assert_eq!(changed.expect(200).body["expires_at"], Value::Null);
    assert_ne!(ask(&new).await.status, 401);

    // Who has left is not named.
    let other = server.member(organization, 15).await;
    sqlx::query("DELETE FROM organization_members WHERE user_id = $1")
        .bind(owner.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let list = server.get(&other.cookie, &path).await.expect(200).body;
    assert_eq!(list[0]["created_by"], Value::Null);
}

/// A recorded page can name any address of this server as its picture.
#[tokio::test]
async fn pictures_and_styles_are_not_asked_for_as_a_person() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let ask = async |path: &str, kind: Option<&str>| {
        let mut request = axum::http::Request::get(path);
        for (name, value) in &owner.cookie.headers() {
            request = request.header(name, value);
        }
        if let Some(kind) = kind {
            request = request.header("sec-fetch-dest", kind);
        }
        let request = request.body(axum::body::Body::empty()).unwrap();
        server.send(request).await.status.as_u16()
    };
    for (kind, status) in [
        (None, 200),
        (Some("empty"), 200),
        (Some("document"), 200),
        (Some("image"), 401),
        (Some("style"), 401),
        (Some("font"), 401),
        (Some("iframe"), 401),
        (Some("video"), 401),
    ] {
        assert_eq!(ask("/api/projects/", kind).await, status, "{kind:?}");
    }
    // Only those of people, organisations and projects are meant to be shown so. It has none.
    assert_eq!(ask("/api/users/@me/picture/", Some("image")).await, 404);
    assert_eq!(ask("/api/users/@me/picture", Some("image")).await, 404);
}

#[tokio::test]
async fn sessions_say_where_and_how() {
    let server = Server::new(false).await;
    let person = server.member(server.organization().await, 1).await;
    let body = crate::support::login(&person.email, PASSWORD);
    let reply = server.call_from("192.0.2.7", "/api/login/", body).await;
    let cookie = As::Cookie(reply.expect(200).cookie().unwrap());
    let path = "/api/users/@me/login_sessions/";
    let all = server.get(&cookie, path).await.expect(200).body;
    let all = all.as_array().unwrap();
    let own = all.iter().find(|session| session["is_current"] == true);
    let own = own.unwrap();
    assert_eq!(
        (&own["address"], &own["method"]),
        (&json!("192.0.2.7"), &json!("password"))
    );
    let last: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT last_login_at FROM users WHERE id = $1")
            .bind(person.id)
            .fetch_one(&server.pool)
            .await
            .unwrap();
    assert!(last.is_some());
}

#[tokio::test]
async fn a_notice_for_all_members() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let path = format!("/api/organizations/{organization}/");
    let notice = json!({
        "message": "Mind the data policy",
        "action": { "label": "Read it", "url": "https://example.com/policy" },
    });
    let change = |body| server.call(&owner.cookie, "PATCH", &path, body);
    let set = change(json!({ "member_notice": notice })).await.expect(200);
    assert_eq!(set.body["member_notice"], notice);
    let me = server
        .get(&member.cookie, "/api/users/@me/")
        .await
        .expect(200);
    assert_eq!(me.body["organization"]["member_notice"], notice);
    let gone = change(json!({ "member_notice": null })).await.expect(200);
    assert!(gone.body["member_notice"].is_null());
}
