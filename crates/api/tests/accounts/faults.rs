//! What the last security check found.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{
    As, PASSWORD, Person, Reply, Server, code, link_token, login, peer, random, reset_link,
};

const NEW: &str = "another good password";
const HOME: &str = "192.0.2.1";

async fn run(server: &Server, query: &'static str, id: i64) {
    let query = sqlx::query(query).bind(id);
    query.execute(&server.pool).await.unwrap();
}

async fn mailed_link(server: &Server, person: &Person) -> String {
    let before = server.mails_to(&person.email).len();
    let ask = server.post(&As::Nobody, "/api/reset/", json!({ "email": person.email }));
    ask.await.expect(200);
    link_token(&server.next_mail_to(&person.email, before).await.text)
}

async fn complete(server: &Server, token: &str, more: Value) -> Reply {
    let mut body = json!({ "token": token, "password": NEW });
    body.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    server.post(&As::Nobody, "/api/reset/complete/", body).await
}

#[tokio::test]
async fn nobody_makes_a_link_for_themselves() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    for level in [8, 15] {
        let admin = server.member(organization, level).await;
        for whom in ["@me".to_owned(), admin.uuid.to_string()] {
            let path = format!("/api/organizations/{organization}/members/{whom}/password_reset/");
            let reply = server.post(&admin.cookie, &path, Value::Null).await;
            reply.expect(403);
        }
    }
}

#[tokio::test]
async fn deleting_an_environment_while_its_users_change_things() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    for _ in 0..10 {
        let (_, teams) = server.project(organization, false, 2).await;
        let path = format!("/api/environments/{}/", teams[1]);
        let open = json!({ "set_current_team": teams[1] });
        let opened =
            (0..4).map(|_| server.call(&owner.cookie, "PATCH", "/api/users/@me/", open.clone()));
        let rename = server.call(&owner.cookie, "PATCH", &path, json!({ "name": "x" }));
        let delete = server.call(&owner.cookie, "DELETE", &path, Value::Null);
        let (opened, renamed, deleted) =
            tokio::join!(futures::future::join_all(opened), rename, delete);
        deleted.expect(204);
        for reply in opened.into_iter().chain([renamed]) {
            assert!(
                [200, 400, 404].contains(&reply.status.as_u16()),
                "{} {}",
                reply.status,
                reply.body
            );
        }
    }
}

/// The request of a project admin arrives while they are being removed.
#[tokio::test]
async fn a_removed_project_admin_makes_no_key() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let member = server.member(organization, 1).await;
    let (project, teams) = server.project(organization, true, 1).await;
    server
        .project_member(organization, project, member.id, true)
        .await;
    let mut db = server.pool.begin().await.unwrap();
    // As the removal does it.
    for query in [
        "SELECT 1 FROM projects WHERE id = $1 FOR NO KEY UPDATE",
        "DELETE FROM project_members WHERE project_id = $1",
    ] {
        let query = sqlx::query(query).bind(project);
        query.execute(&mut *db).await.unwrap();
    }
    let path = format!("/api/environments/{}/project_secret_api_keys/", teams[0]);
    let new = server.post(&member.cookie, &path, json!({ "label": "x" }));
    let reply = server.while_locked(db, new).await;
    reply.expect(404);
}

#[tokio::test]
async fn a_request_loses_the_rights_that_its_key_lost() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (project, _) = server.project(organization, false, 1).await;
    let key = server.personal_key(owner.id, &["*"], None, None).await;
    let mut db = server.pool.begin().await.unwrap();
    for query in [
        "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
        "UPDATE personal_api_keys SET scopes = '{insight:read}' WHERE user_id = $1",
    ] {
        let query = sqlx::query(query).bind(owner.id);
        query.execute(&mut *db).await.unwrap();
    }
    let path = format!("/api/projects/{project}/");
    let change = server.call(&key, "PATCH", &path, json!({ "name": "x" }));
    server.while_locked(db, change).await.expect(403);
}

/// Uses up what all addresses together may try without waiting.
async fn flood(server: &Server, email: &str) {
    for last in 0..101 {
        let from = format!("203.0.113.{last}");
        let wrong = server.call_from(&from, "/api/login/", login(email, "wrong"));
        wrong.await.expect(400);
    }
    server.clock.sleeps();
}

#[tokio::test]
async fn known_addresses_are_forgotten_with_the_password() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let sign_in = async |password: &str| {
        let body = login(&person.email, password);
        server
            .call_from(HOME, "/api/login/", body)
            .await
            .expect(200);
        server.clock.sleeps()
    };
    sign_in(PASSWORD).await;
    let change = json!({ "password": NEW, "current_password": PASSWORD });
    let change = server.call(&person.cookie, "PATCH", "/api/users/@me/", change);
    change.await.expect(200);
    flood(&server, &person.email).await;
    assert_eq!(sign_in(NEW).await, [5]);
    // Now it is known again.
    let wrong = server.call_from("203.0.113.200", "/api/login/", login(&person.email, "x"));
    wrong.await.expect(400);
    server.clock.sleeps();
    assert!(sign_in(NEW).await.is_empty());
}

/// Whoever has the password can try codes from many addresses.
#[tokio::test]
async fn wrong_codes_from_everywhere_do_not_stop_the_right_one() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let secret = server.second_factor(person.id).await;
    let send = async |address: &str, token: &str| {
        let pending = server.pending(person.id).await;
        let mut request = server.request(&pending, "POST", "/api/login/token/");
        request.extensions_mut().insert(peer(address));
        let headers = request.headers_mut();
        headers.insert("content-type", "application/json".parse().unwrap());
        *request.body_mut() = json!({ "token": token }).to_string().into();
        server.send(request).await.status.as_u16()
    };
    for number in 0..80 {
        assert_eq!(send(&format!("203.0.113.{number}"), "x").await, 400);
    }
    assert_eq!(send(HOME, &code(&secret, 0)).await, 200);
    // An address that is known has the same limit as others: ten. One of the 80 has the same
    // place in the limiter in about 1 of 200 runs, and then it has used one of them.
    for _ in 0..9 {
        assert_eq!(send(HOME, "x").await, 400);
    }
    assert!([400, 429].contains(&send(HOME, "x").await));
    assert_eq!(send(HOME, "x").await, 429);
}

#[tokio::test]
async fn a_reset_ends_what_the_session_made_for_others() {
    let server = Server::new(true).await;
    let without_mail = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let invites = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": format!("{}@example.com", random()) });
    let invite = without_mail.post(&owner.cookie, &invites, invite).await;
    let invite = link_token(invite.expect(201).body["invite_link"].as_str().unwrap());
    let link = reset_link(&without_mail, organization, &owner, &member).await;

    let token = mailed_link(&server, &owner).await;
    complete(&server, &token, json!({})).await.expect(200);
    let show = format!("/api/signup/{invite}/");
    server.get(&As::Nobody, &show).await.expect(404);
    complete(&server, &link, json!({})).await.expect(400);
}

#[tokio::test]
async fn a_reset_leaves_an_organisation_with_nobody_else() {
    let server = Server::new(true).await;
    // With events, with another member, with neither.
    for (events, other, status) in [(true, false, 409), (false, true, 409), (false, false, 200)] {
        let organization = server.organization().await;
        let person = server.member(organization, 15).await;
        let (_, teams) = server.project(organization, false, 1).await;
        if events {
            let events = "UPDATE teams SET ingested_event = true WHERE id = $1";
            run(&server, events, teams[0]).await;
        }
        if other {
            server.member(organization, 8).await;
        }
        let token = mailed_link(&server, &person).await;
        let leave = json!({ "leave_organizations": [organization] });
        let done = complete(&server, &token, leave).await;
        assert_eq!(done.status, status, "{}", done.body);
        let exists: bool = sqlx::query_scalar(
            "SELECT deletion_requested_at IS NULL FROM organizations WHERE id = $1",
        )
        .bind(organization)
        .fetch_one(&server.pool)
        .await
        .unwrap();
        assert_eq!(exists, status == 409);
        if status == 409 {
            // It works without leaving.
            complete(&server, &token, json!({})).await.expect(200);
        } else {
            assert_eq!(done.body["deleted_organizations"], 1);
        }
    }
}

#[tokio::test]
async fn few_mails_to_confirm_an_address() {
    let server = Server::new(true).await;
    let person = server.person().await;
    let path = "/api/users/@me/request_email_verification/";
    let asks = (0..20).map(|_| server.post(&person.cookie, path, Value::Null));
    let replies = futures::future::join_all(asks).await;
    let sent = replies.iter().filter(|reply| reply.status == 200).count();
    assert_eq!((sent, server.mails_to(&person.email).len()), (3, 3));
}

#[tokio::test]
async fn a_wrong_code_of_a_reset_names_its_field() {
    let server = Server::new(true).await;
    let person = server.person().await;
    server.second_factor(person.id).await;
    let token = mailed_link(&server, &person).await;
    let wrong = complete(&server, &token, json!({ "code": "aaaaa-aaaaa" })).await;
    assert_eq!(wrong.expect(400).body["attr"], "code");
}

#[tokio::test]
async fn links_only_work_for_their_purpose() {
    let server = Server::new(true).await;
    let person = server.person().await;
    let reset = mailed_link(&server, &person).await;
    let confirm = "/api/users/@me/verify_email/";
    let reply = server.post(&person.cookie, confirm, json!({ "token": reset }));
    assert_eq!(reply.await.expect(400).code(), "invalid_token");
    let ask = "/api/users/@me/request_email_verification/";
    server
        .post(&person.cookie, ask, Value::Null)
        .await
        .expect(200);
    let token = link_token(&server.next_mail_to(&person.email, 1).await.text);
    let reply = complete(&server, &token, json!({})).await.expect(400);
    assert_eq!(reply.code(), "invalid_token");
    let reply = server.post(&person.cookie, confirm, json!({ "token": token }));
    reply.await.expect(200);
    complete(&server, &reset, json!({})).await.expect(200);
}

#[tokio::test]
async fn things_of_others_are_not_found() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 2).await;
    let keys = |team: i64| format!("/api/environments/{team}/project_secret_api_keys/");
    let key = json!({ "label": "x" });
    let key = server.post(&owner.cookie, &keys(teams[0]), key).await;
    let key = key.expect(201).body["id"].as_str().unwrap().to_owned();
    let other = server.organization().await;
    let stranger = server.member(other, 15).await;
    let (_, others) = server.project(other, false, 1).await;
    let invites = |id: Uuid| format!("/api/organizations/{id}/invites/");
    let invite = json!({ "target_email": format!("{}@example.com", random()) });
    let invite = server.post(&owner.cookie, &invites(organization), invite);
    let invite = invite.await.expect(201).body["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for (who, list, id, status) in [
        (&owner, keys(teams[1]), &key, 404),
        (&stranger, keys(others[0]), &key, 404),
        (&owner, keys(teams[0]), &key, 204),
        (&stranger, invites(other), &invite, 404),
        (&owner, invites(organization), &invite, 204),
    ] {
        let path = format!("{list}{id}/");
        let reply = server.call(&who.cookie, "DELETE", &path, Value::Null).await;
        assert_eq!(reply.status, status, "{path}");
    }
}

/// `analytics reset-password`
#[tokio::test]
async fn the_operator_makes_a_link() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let site = "https://analytics.example.com";
    let email = person.email.to_uppercase();
    let link = app_api::accounts::reset_link(&server.pool, site, &email).await;
    let link = link.unwrap();
    assert!(link.starts_with("https://analytics.example.com/reset/"));
    complete(&server, &link_token(&link), json!({}))
        .await
        .expect(200);
    let body = login(&person.email, NEW);
    server
        .post(&As::Nobody, "/api/login/", body)
        .await
        .expect(200);
    let unknown = app_api::accounts::reset_link(&server.pool, site, "nobody@example.com");
    assert!(unknown.await.is_err());
}

/// Runs the program itself, as someone on the server would.
#[tokio::test]
async fn the_command_prints_a_link() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let run = |email: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_analytics"))
            .args(["reset-password", email])
            .env("PUBLIC_URL", "https://analytics.example.com")
            .env("SECRET_KEY", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
            .output()
            .unwrap()
    };
    let done = run(&person.email);
    let errors = String::from_utf8(done.stderr).unwrap();
    assert!(done.status.success(), "{errors}");
    let link = String::from_utf8(done.stdout).unwrap();
    assert!(link.starts_with("https://analytics.example.com/reset/"));
    let token = link_token(link.trim());
    complete(&server, &token, json!({})).await.expect(200);
    let body = login(&person.email, NEW);
    let who = server.post(&As::Nobody, "/api/login/", body).await;
    who.expect(200);

    let unknown = run("nobody@example.com");
    assert!(!unknown.status.success() && unknown.stdout.is_empty());
    let errors = String::from_utf8(unknown.stderr).unwrap();
    assert!(errors.contains("no active user"), "{errors}");
}
