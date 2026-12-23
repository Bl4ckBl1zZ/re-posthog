//! Who may do what, for every kind of caller.

use app_core::auth::{Authorizer as _, Level, Scope};
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use axum::body::Body;
use axum::http::{HeaderMap, header};
use serde_json::json;

use crate::support::{As, Server};

/// What a request got: a level, or the status of the error.
fn outcome(result: Result<Level, ApiError>) -> Result<Level, u16> {
    use axum::response::IntoResponse as _;
    result.map_err(|error| error.into_response().status().as_u16())
}

#[tokio::test]
async fn every_kind_of_caller() {
    let server = Server::new(false).await;
    let auth = &server.accounts;
    let organization = server.organization().await;
    let other = server.organization().await;
    let (open, open_teams) = server.project(organization, false, 2).await;
    let (private, private_teams) = server.project(organization, true, 1).await;
    let (first, second, hidden) = (open_teams[0], open_teams[1], private_teams[0]);

    let owner = server.member(organization, 15).await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let inside = server.member(organization, 1).await;
    server
        .project_member(organization, private, inside.id, false)
        .await;
    let lead = server.member(organization, 1).await;
    server
        .project_member(organization, private, lead.id, true)
        .await;
    server
        .project_member(organization, open, lead.id, true)
        .await;
    let stranger = server.member(other, 15).await;

    let all = ["*"];
    let key = |user, scopes: &'static [&'static str]| server.personal_key(user, scopes, None, None);
    let owner_all = key(owner.id, &["*"]).await;
    let owner_read = key(owner.id, &["insight:read"]).await;
    let owner_write = key(owner.id, &["insight:write"]).await;
    let owner_else = key(owner.id, &["cohort:write"]).await;
    let owner_none = key(owner.id, &[]).await;
    let member_all = key(member.id, &["*"]).await;
    let one = [first];
    let first_only = server.personal_key(owner.id, &all, Some(&one), None).await;
    let no_teams = server.personal_key(owner.id, &all, Some(&[]), None).await;
    let here = [organization];
    let here_only = server.personal_key(owner.id, &all, None, Some(&here)).await;
    let elsewhere = [other];
    let there_only = server
        .personal_key(owner.id, &all, None, Some(&elsewhere))
        .await;
    let secret = server.team_key(first, &["insight:read"]).await;

    let unknown = As::Key("phx_unknown".into());

    use Level::{Admin, Member, Owner};
    const NO: u16 = 401;
    const SCOPE: u16 = 403;
    const HIDDEN: u16 = 404;
    // The caller, then reading and writing `insight` in: the first environment of
    // the open project, the second one, the private one.
    type Row<'a> = (&'a str, &'a As, [Result<Level, u16>; 6]);
    let rows: Vec<Row> = vec![
        ("nobody", &As::Nobody, [Err(NO); 6]),
        ("owner", &owner.cookie, [Ok(Owner); 6]),
        ("admin", &admin.cookie, [Ok(Admin); 6]),
        (
            "member",
            &member.cookie,
            [
                Ok(Member),
                Ok(Member),
                Ok(Member),
                Ok(Member),
                Err(HIDDEN),
                Err(HIDDEN),
            ],
        ),
        ("project member", &inside.cookie, [Ok(Member); 6]),
        ("project admin", &lead.cookie, [Ok(Admin); 6]),
        ("another organisation", &stranger.cookie, [Err(HIDDEN); 6]),
        ("key with every scope", &owner_all, [Ok(Owner); 6]),
        (
            "key that reads",
            &owner_read,
            [
                Ok(Owner),
                Err(SCOPE),
                Ok(Owner),
                Err(SCOPE),
                Ok(Owner),
                Err(SCOPE),
            ],
        ),
        ("key that writes", &owner_write, [Ok(Owner); 6]),
        ("key for something else", &owner_else, [Err(SCOPE); 6]),
        ("key without scopes", &owner_none, [Err(SCOPE); 6]),
        (
            "key of a member",
            &member_all,
            [
                Ok(Member),
                Ok(Member),
                Ok(Member),
                Ok(Member),
                Err(HIDDEN),
                Err(HIDDEN),
            ],
        ),
        (
            "key for one environment",
            &first_only,
            [
                Ok(Owner),
                Ok(Owner),
                Err(HIDDEN),
                Err(HIDDEN),
                Err(HIDDEN),
                Err(HIDDEN),
            ],
        ),
        ("key for no environment", &no_teams, [Err(HIDDEN); 6]),
        ("key for the organisation", &here_only, [Ok(Owner); 6]),
        (
            "key for another organisation",
            &there_only,
            [Err(HIDDEN); 6],
        ),
        (
            "secret key",
            &secret,
            [
                Ok(Member),
                Err(SCOPE),
                Err(HIDDEN),
                Err(HIDDEN),
                Err(HIDDEN),
                Err(HIDDEN),
            ],
        ),
        ("unknown key", &unknown, [Err(NO); 6]),
    ];
    let (read, write) = (Scope::read("insight"), Scope::write("insight"));
    for (name, who, expected) in rows {
        let headers = who.headers();
        let mut index = 0;
        for team in [first, second, hidden] {
            for scope in [read, write] {
                let access = auth.team(&headers, TeamId(team), scope).await;
                let access = access.inspect(|access| assert_eq!(access.team.id, TeamId(team)));
                let result = outcome(access.map(|access| access.level));
                assert_eq!(result, expected[index], "{name}, team {index}, {scope:?}");
                index += 1;
            }
        }
    }

    // The same for whole projects: reading and writing the open and the private one.
    type ProjectRow<'a> = (&'a str, &'a As, [Result<Level, u16>; 4]);
    let rows: Vec<ProjectRow> = vec![
        ("nobody", &As::Nobody, [Err(NO); 4]),
        ("owner", &owner.cookie, [Ok(Owner); 4]),
        (
            "member",
            &member.cookie,
            [Ok(Member), Ok(Member), Err(HIDDEN), Err(HIDDEN)],
        ),
        ("project admin", &lead.cookie, [Ok(Admin); 4]),
        ("another organisation", &stranger.cookie, [Err(HIDDEN); 4]),
        (
            "key that reads",
            &owner_read,
            [Ok(Owner), Err(SCOPE), Ok(Owner), Err(SCOPE)],
        ),
        // Changes would also reach the second environment.
        (
            "key for one environment",
            &first_only,
            [Ok(Owner), Err(HIDDEN), Err(HIDDEN), Err(HIDDEN)],
        ),
        ("key for no environment", &no_teams, [Err(HIDDEN); 4]),
        (
            "key for another organisation",
            &there_only,
            [Err(HIDDEN); 4],
        ),
        ("secret key", &secret, [Err(SCOPE); 4]),
    ];
    for (name, who, expected) in rows {
        let headers = who.headers();
        let mut index = 0;
        for project in [open, private] {
            for scope in [read, write] {
                let access = auth.project(&headers, ProjectId(project), scope).await;
                let result = outcome(access.map(|access| access.level));
                assert_eq!(
                    result, expected[index],
                    "{name}, project {index}, {scope:?}"
                );
                index += 1;
            }
        }
    }
}

#[tokio::test]
async fn server_sdks() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 2).await;
    let member = server.member(organization, 1).await;
    let (_, strange) = server.project(server.organization().await, false, 1).await;
    let (token, second) = (server.token(teams[0]).await, server.token(teams[1]).await);
    let strange = server.token(strange[0]).await;
    let scope = Scope::read("feature_flag");
    let secret = server.team_key(teams[0], &["feature_flag:read"]).await;
    let personal = server
        .personal_key(member.id, &["feature_flag:read"], None, None)
        .await;
    let unscoped = server.personal_key(member.id, &["insight:read"], None, None);
    let unscoped = unscoped.await;
    for (who, token, expected) in [
        (&secret, None, Ok(teams[0])),
        (&secret, Some(&token), Ok(teams[0])),
        (&secret, Some(&second), Err(401)),
        (&personal, Some(&token), Ok(teams[0])),
        (&personal, Some(&second), Ok(teams[1])),
        (&personal, None, Err(401)),
        (&personal, Some(&"phc_unknown".to_owned()), Err(401)),
        (&personal, Some(&strange), Err(404)),
        (&unscoped, Some(&token), Err(403)),
        // A page of any origin may call these paths.
        (&member.cookie, Some(&token), Err(401)),
        (&As::Nobody, Some(&token), Err(401)),
    ] {
        let headers = who.headers();
        let token = token.map(String::as_str);
        let access = server.accounts.sdk(&headers, token, scope).await;
        let result = access.map(|access| access.team.id.0).map_err(|error| {
            use axum::response::IntoResponse as _;
            error.into_response().status().as_u16()
        });
        assert_eq!(result, expected, "{who:?} with {token:?}");
    }
}

#[tokio::test]
async fn changes_with_a_cookie_need_our_origin() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let owner = server.member(organization, 15).await;
    let status = async |origin: Option<&str>, scope| {
        let mut headers = owner.cookie.headers();
        headers.remove(header::ORIGIN);
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        let access = server
            .accounts
            .team(&headers, TeamId(teams[0]), scope)
            .await;
        outcome(access.map(|access| access.level))
    };
    let (read, write) = (Scope::read("insight"), Scope::write("insight"));
    assert_eq!(status(None, read).await, Ok(Level::Owner));
    assert_eq!(
        status(Some("http://localhost:8000"), write).await,
        Ok(Level::Owner)
    );
    for origin in [
        None,
        Some("null"),
        Some("https://localhost:8000"),
        Some("http://localhost:8000.evil.example"),
        Some("http://evil.example"),
    ] {
        assert_eq!(status(origin, write).await, Err(403), "{origin:?}");
    }
    // Over HTTP, before anything is changed.
    let request = axum::http::Request::post("/api/logout/")
        .header(header::ORIGIN, "http://evil.example")
        .body(axum::body::Body::empty());
    server.send(request.unwrap()).await.expect(403);
    server
        .post(
            &As::Nobody,
            "/api/login/",
            json!({ "email": "a@b.de", "password": "x" }),
        )
        .await
        .expect(400);
}

#[tokio::test]
async fn access_ends_at_once() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (project, teams) = server.project(organization, true, 1).await;
    let owner = server.member(organization, 15).await;
    let person = server.member(organization, 8).await;
    let key = server.personal_key(person.id, &["*"], None, None).await;
    let level = async |who: &As| {
        let scope = Scope::read("insight");
        let headers = who.headers();
        let access = server.accounts.team(&headers, TeamId(teams[0]), scope);
        outcome(access.await.map(|access| access.level))
    };
    assert_eq!(level(&key).await, Ok(Level::Admin));

    // A key follows its user: admin, member without the project, project member.
    let path = format!("/api/organizations/{organization}/members/{}/", person.uuid);
    let demote = server.call(&owner.cookie, "PATCH", &path, json!({ "level": 1 }));
    demote.await.expect(200);
    assert_eq!(level(&key).await, Err(404));
    let project_path = format!("/api/projects/{project}/members/{}/", person.uuid);
    let add = server.call(&owner.cookie, "PUT", &project_path, json!({}));
    add.await.expect(204);
    assert_eq!(level(&key).await, Ok(Level::Member));

    let remove = server.call(&owner.cookie, "DELETE", &path, json!(null));
    remove.await.expect(204);
    assert_eq!(level(&key).await, Err(404));
    assert_eq!(level(&person.cookie).await, Err(404));
    // Coming back does not bring back the place in the private project.
    server.join(organization, &person, 1).await;
    assert_eq!(level(&key).await, Err(404));

    sqlx::query("UPDATE users SET is_active = false WHERE id = $1")
        .bind(person.id)
        .execute(&server.pool)
        .await
        .unwrap();
    assert_eq!(level(&key).await, Err(401));
    assert_eq!(level(&person.cookie).await, Err(401));
}

#[tokio::test]
async fn an_organisation_can_require_a_second_factor() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let key = server.personal_key(member.id, &["*"], None, None).await;
    let path = format!("/api/organizations/{organization}/");
    let enforce = json!({ "enforce_2fa": true });
    let refused = server.call(&owner.cookie, "PATCH", &path, enforce.clone());
    assert_eq!(refused.await.expect(400).body["attr"], "enforce_2fa");
    server.second_factor(owner.id).await;
    let turned_on = server.call(&owner.cookie, "PATCH", &path, enforce);
    turned_on.await.expect(200);

    let environment = format!("/api/environments/{}/", teams[0]);
    for who in [&member.cookie, &key] {
        server.get(who, &path).await.expect(403);
        server.get(who, &environment).await.expect(403);
        let projects = server.get(who, "/api/projects/").await.expect(200);
        assert_eq!(projects.body["count"], 0);
        let me = server.get(who, "/api/users/@me/").await.expect(200);
        assert!(me.body["organization"].is_null() && me.body["team"].is_null());
    }
    server.second_factor(member.id).await;
    server.get(&member.cookie, &environment).await.expect(200);
    let off = json!({ "current_password": crate::support::PASSWORD });
    let off = server.post(&member.cookie, "/api/users/@me/two_factor_disable/", off);
    off.await.expect(409);
}

#[tokio::test]
async fn expired_credentials_and_other_schemes() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let key = server.personal_key(person.id, &["*"], None, None).await;
    server.get(&key, "/api/users/@me/").await.expect(200);
    for table in [
        "UPDATE personal_api_keys SET expires_at = now() - interval '1 second' WHERE user_id = $1",
        "UPDATE sessions SET expires_at = now() - interval '1 second' WHERE user_id = $1",
    ] {
        let update = sqlx::query(table).bind(person.id);
        update.execute(&server.pool).await.unwrap();
    }
    server.get(&key, "/api/users/@me/").await.expect(401);
    server
        .get(&person.cookie, "/api/users/@me/")
        .await
        .expect(401);

    // A proxy with Basic authentication does not get in the way of the cookie, but
    // a wrong key is not replaced by it.
    let session = server.session(person.id).await;
    let with = async |value: &str| {
        let mut headers: HeaderMap = session.headers();
        headers.insert(header::AUTHORIZATION, value.parse().unwrap());
        let mut request = axum::http::Request::get("/api/users/@me/");
        *request.headers_mut().unwrap() = headers;
        let request = request.body(axum::body::Body::empty()).unwrap();
        server.send(request).await.status.as_u16()
    };
    assert_eq!(with("Basic dTpw").await, 200);
    assert_eq!(with("Bearer phx_wrong").await, 401);
}

/// Handlers read the whole body, and make many times its size of it, before they look at
/// the key.
#[tokio::test]
async fn strangers_cannot_send_much() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let body = |size: usize| format!("{{\"query\":[{}0]}}", "0,".repeat(size / 2));
    let post = |who: &As, path: &str, body: String, is_known: bool| {
        let mut request = server.request(who, "POST", path);
        let json = "application/json".parse().unwrap();
        request.headers_mut().insert(header::CONTENT_TYPE, json);
        *request.body_mut() = match is_known {
            true => Body::from(body),
            // In parts, without the size.
            false => Body::from_stream(futures::stream::iter([Ok::<_, std::io::Error>(body)])),
        };
        server.send(request)
    };
    let wrong = As::Key("phx_wrong".into());
    for path in ["/api/environments/1/query/", "/api/login/", "/mcp"] {
        for who in [&As::Nobody, &wrong] {
            let answer = post(who, path, body(100_000), true).await;
            assert_eq!(answer.status, 401, "{path} {who:?}");
            let answer = post(who, path, body(100_000), false).await;
            assert!(answer.status.is_client_error(), "{path} {who:?}");
        }
    }
    for (size, expected) in [(1000, "required"), (100_000, "parse_error")] {
        let answer = post(&As::Nobody, "/api/login/", body(size), false).await;
        assert_eq!(answer.code(), expected);
    }
    // Nobody has this project, but the person is known.
    let path = "/api/environments/1/query/";
    let answer = post(&person.cookie, path, body(100_000), true).await;
    assert_ne!(answer.status, 401);
}

/// Somebody whose second factor at PostHog was a passkey.
#[tokio::test]
async fn whoever_lost_a_passkey_sets_up_an_authenticator_app_first() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let member = server.member(organization, 1).await;
    let key = server.personal_key(member.id, &["*"], None, None).await;
    let due = "UPDATE users SET second_factor_due = true WHERE id = $1";
    sqlx::query(due)
        .bind(member.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let environment = format!("/api/environments/{}/", teams[0]);
    let refused = server.get(&member.cookie, &environment).await;
    refused.expect(403);
    let me = server.get(&member.cookie, "/api/users/@me/").await;
    let me = me.expect(200).body;
    // So the web app shows the page that sets one up.
    assert!(me["organization"].is_null() && me["organization_refusal"].is_null());
    assert_eq!(me["is_2fa_enabled"], false);
    // A key never needed one, and what uses it goes on.
    server.get(&key, &environment).await.expect(200);

    let secret = server.second_factor(member.id).await;
    let open = "UPDATE totp_devices SET confirmed_at = NULL WHERE user_id = $1";
    sqlx::query(open)
        .bind(member.id)
        .execute(&server.pool)
        .await
        .unwrap();
    server.get(&member.cookie, &environment).await.expect(403);
    let token = json!({ "token": crate::support::code(&secret, 0) });
    let set_up = server.post(&member.cookie, "/api/users/@me/two_factor_validate/", token);
    set_up.await.expect(200);
    server.get(&member.cookie, &environment).await.expect(200);
    // From now on it is up to them.
    let off = json!({ "current_password": crate::support::PASSWORD });
    let off = server.post(&member.cookie, "/api/users/@me/two_factor_disable/", off);
    off.await.expect(200);
    server.get(&member.cookie, &environment).await.expect(200);
}

#[tokio::test]
async fn new_projects_start_with_the_choice_about_client_addresses() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let path = format!("/api/organizations/{organization}/");
    for drops in [true, false] {
        let choice = json!({ "default_anonymize_ips": drops });
        let changed = server.call(&owner.cookie, "PATCH", &path, choice).await;
        assert_eq!(changed.expect(200).body["default_anonymize_ips"], drops);
        let name = json!({ "name": "New" });
        let project = server
            .post(&owner.cookie, &format!("{path}projects/"), name.clone())
            .await
            .expect(201)
            .body;
        let more = format!("/api/projects/{}/environments/", project["id"]);
        server.post(&owner.cookie, &more, name).await.expect(201);
        let kept = "SELECT anonymize_ips FROM teams WHERE project_id = $1";
        let kept: Vec<bool> = sqlx::query_scalar(kept)
            .bind(project["id"].as_i64())
            .fetch_all(&server.pool)
            .await
            .unwrap();
        assert_eq!(kept, [drops, drops]);
    }
}
