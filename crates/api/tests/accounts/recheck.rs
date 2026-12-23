//! What the second security check found, and checks that a planted bug got past.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{
    As, ORIGIN, PASSWORD, Person, Reply, Server, code, link_token, login, random, reset_link,
};

const NEW: &str = "another good password";
const HOME: &str = "192.0.2.1";
const ELSEWHERE: &str = "198.51.100.1";

async fn run(server: &Server, query: &'static str, id: i64) {
    let query = sqlx::query(query).bind(id);
    query.execute(&server.pool).await.unwrap();
}

async fn number(server: &Server, query: &'static str, id: i64) -> i64 {
    let query = sqlx::query_scalar(query).bind(id);
    query.fetch_one(&server.pool).await.unwrap()
}

const KEYS: &str = "SELECT count(*) FROM personal_api_keys WHERE user_id = $1";
const CODES: &str = "SELECT count(*) FROM backup_codes WHERE user_id = $1";
const DEVICES: &str = "SELECT count(*) FROM totp_devices WHERE user_id = $1";
const CONFIRM: &str = "UPDATE users SET email_verified_at = now() WHERE id = $1";

async fn complete(server: &Server, token: &str, more: Value) -> Reply {
    let mut body = json!({ "token": token, "password": NEW });
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    server.post(&As::Nobody, "/api/reset/complete/", body).await
}

async fn mailed_link(server: &Server, person: &Person) -> String {
    let before = server.mails_to(&person.email).len();
    let ask = json!({ "email": person.email });
    let ask = server.post(&As::Nobody, "/api/reset/", ask);
    ask.await.expect(200);
    link_token(&server.next_mail_to(&person.email, before).await.text)
}

/// The password is reset while its thief changes it.
#[tokio::test]
async fn a_change_does_not_undo_a_reset() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let mut db = server.pool.begin().await.unwrap();
    // The session stays, so that only the password tells.
    for query in [
        "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
        "UPDATE users SET password_hash = '!reset' WHERE id = $1",
    ] {
        let query = sqlx::query(query).bind(person.id);
        query.execute(&mut *db).await.unwrap();
    }
    let body = json!({ "password": NEW, "current_password": PASSWORD });
    let change = server.call(&person.cookie, "PATCH", "/api/users/@me/", body);
    let reply = server.while_locked(db, change).await;
    assert_eq!(reply.expect(400).code(), "invalid_password");
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(person.id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(hash, "!reset");
}

/// Each change ends the links for a new password.
#[tokio::test]
async fn password_changes_are_limited() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let (mut old, mut new) = (PASSWORD, NEW);
    let mut changes = 0;
    loop {
        let body = json!({ "password": new, "current_password": old });
        let reply = server.call(&person.cookie, "PATCH", "/api/users/@me/", body);
        let reply = reply.await;
        if reply.status == 429 {
            break;
        }
        reply.expect(200);
        (old, new) = (new, old);
        changes += 1;
        assert!(changes <= 5, "no limit");
    }
    assert_eq!(changes, 5);
}

#[tokio::test]
async fn an_address_is_confirmed_by_its_user_only() {
    let server = Server::new(true).await;
    let person = server.person().await;
    let other = server.person().await;
    let setup = "/api/users/@me/two_factor_start_setup/";
    let password = json!({ "current_password": PASSWORD });
    let refused = server.post(&person.cookie, setup, password.clone()).await;
    assert_eq!(refused.expect(400).code(), "email_not_verified");

    let ask = "/api/users/@me/request_email_verification/";
    server
        .post(&person.cookie, ask, Value::Null)
        .await
        .expect(200);
    let token = json!({ "token": link_token(&server.mail_to(&person.email).await.text) });
    let confirm = "/api/users/@me/verify_email/";
    server
        .post(&As::Nobody, confirm, token.clone())
        .await
        .expect(401);
    let wrong = server.post(&other.cookie, confirm, token.clone()).await;
    assert_eq!(wrong.expect(400).code(), "invalid_token");
    let me = server.get(&person.cookie, "/api/users/@me/").await.body;
    assert_eq!(me["is_email_verified"], false);
    server
        .post(&person.cookie, confirm, token.clone())
        .await
        .expect(200);
    server
        .post(&person.cookie, confirm, token)
        .await
        .expect(400);
    let me = server.get(&person.cookie, "/api/users/@me/").await.body;
    assert_eq!(me["is_email_verified"], true);
    server
        .post(&person.cookie, setup, password)
        .await
        .expect(200);

    // The link does not set a password, and no second one is sent.
    server
        .post(&person.cookie, ask, Value::Null)
        .await
        .expect(200);
    assert_eq!(server.mails_to(&person.email).len(), 1);
    let without = Server::new(false).await;
    let reply = without.post(&person.cookie, ask, Value::Null).await;
    assert_eq!(reply.expect(400).code(), "email_not_available");
}

#[tokio::test]
async fn a_reset_of_an_unconfirmed_account_needs_its_second_factor() {
    let server = Server::new(true).await;
    let person = server.person().await;
    let secret = server.second_factor(person.id).await;
    server
        .backup_codes(person.id, &["aaaaa-aaaaa", "bbbbb-bbbbb"])
        .await;
    let token = mailed_link(&server, &person).await;
    let check = json!({ "token": token });
    let info = server.post(&As::Nobody, "/api/reset/check/", check).await;
    let info = info.expect(200).body;
    assert_eq!(
        (&info["needs_code"], &info["is_email_verified"]),
        (&json!(true), &json!(false))
    );
    let missing = complete(&server, &token, json!({})).await.expect(400);
    assert_eq!(missing.code(), "2fa_required");
    let wrong = complete(&server, &token, json!({ "code": "ccccc-ccccc" })).await;
    assert_eq!(wrong.expect(400).code(), "2fa_invalid");
    let done = complete(&server, &token, json!({ "code": "aaaaa-aaaaa" })).await;
    assert_eq!(done.expect(200).body["removed_second_factor"], false);
    // The device and the other backup code stay.
    assert_eq!(number(&server, DEVICES, person.id).await, 1);
    assert_eq!(number(&server, CODES, person.id).await, 1);

    // The address is confirmed now. The login still asks for the code.
    let token = mailed_link(&server, &person).await;
    complete(&server, &token, json!({})).await.expect(200);
    let first = server.post(&As::Nobody, "/api/login/", login(&person.email, NEW));
    let first = first.await.expect(401);
    assert_eq!(first.code(), "2fa_required");
    let pending = As::Cookie(first.cookie().unwrap());
    let body = json!({ "token": code(&secret, 0) });
    let second = server.post(&pending, "/api/login/token/", body).await;
    second.expect(200);
}

/// Only the user knows whether keys and organisations of the account are theirs.
#[tokio::test]
async fn a_reset_asks_what_to_do_with_keys() {
    let server = Server::new(true).await;
    for remove in [true, false] {
        let organization = server.organization().await;
        server.member(organization, 15).await;
        let person = server.member(organization, 1).await;
        let key = server.personal_key(person.id, &["*"], None, None).await;
        let token = mailed_link(&server, &person).await;
        let check = json!({ "token": token });
        let info = server.post(&As::Nobody, "/api/reset/check/", check).await;
        let info = info.expect(200).body;
        assert_eq!(info["email"], person.email);
        assert_eq!(info["api_keys"][0]["label"], "test");
        assert_eq!(info["organizations"][0]["id"], json!(organization));
        let asked = complete(&server, &token, json!({})).await.expect(400);
        assert_eq!(asked.code(), "choice_required");
        let leave = if remove { vec![organization] } else { vec![] };
        let choice = json!({ "remove_api_keys": remove, "leave_organizations": leave });
        let done = complete(&server, &token, choice).await.expect(200).body;
        assert_eq!(done["removed_api_keys"], i64::from(remove));
        assert_eq!(done["left_organizations"], i64::from(remove));
        let status = server.get(&key, "/api/users/@me/").await.status;
        assert_eq!(status, if remove { 401 } else { 200 });
        let count = "SELECT count(*) FROM organization_members WHERE user_id = $1";
        assert_eq!(number(&server, count, person.id).await, i64::from(!remove));
        let detail: Value = sqlx::query_scalar(
            "SELECT detail FROM activity_log WHERE organization_id = $1 AND action = 'password_reset'",
        )
        .bind(organization)
        .fetch_one(&server.pool)
        .await
        .unwrap();
        assert_eq!(detail["removed_api_keys"], i64::from(remove));
    }

    // With a confirmed address the account was never someone else's.
    let person = server.person().await;
    run(&server, CONFIRM, person.id).await;
    let key = server.personal_key(person.id, &["*"], None, None).await;
    let token = mailed_link(&server, &person).await;
    let check = server.post(&As::Nobody, "/api/reset/check/", json!({ "token": token }));
    // They are shown, but nobody has to choose.
    let keys = check.await.expect(200).body["api_keys"].clone();
    assert_eq!(keys.as_array().unwrap().len(), 1);
    complete(&server, &token, json!({})).await.expect(200);
    server.get(&key, "/api/users/@me/").await.expect(200);
}

#[tokio::test]
async fn an_admin_chooses_what_a_reset_removes() {
    for mail in [false, true] {
        let server = Server::new(mail).await;
        let organization = server.organization().await;
        let owner = server.member(organization, 15).await;
        for (factor, keys) in [(false, false), (true, false), (false, true), (true, true)] {
            let member = server.member(organization, 1).await;
            if !mail {
                run(&server, CONFIRM, member.id).await;
            }
            server.second_factor(member.id).await;
            server.backup_codes(member.id, &["aaaaa-aaaaa"]).await;
            server.personal_key(member.id, &["*"], None, None).await;
            let path = format!(
                "/api/organizations/{organization}/members/{}/password_reset/",
                member.uuid
            );
            let options = json!({ "remove_second_factor": factor, "remove_api_keys": keys });
            let made = server.post(&owner.cookie, &path, options).await.expect(200);
            let token = match made.body["link"].as_str() {
                Some(link) => link_token(link),
                None => link_token(&server.mail_to(&member.email).await.text),
            };
            let mut more = json!({});
            if mail && !factor {
                more["code"] = json!("aaaaa-aaaaa");
            }
            if mail && !keys {
                more["remove_api_keys"] = json!(false);
            }
            let done = complete(&server, &token, more).await.expect(200).body;
            assert_eq!(done["removed_second_factor"], factor);
            assert_eq!(done["removed_api_keys"], i64::from(keys));
            assert_eq!(
                number(&server, DEVICES, member.id).await,
                i64::from(!factor)
            );
            assert_eq!(number(&server, KEYS, member.id).await, i64::from(!keys));
            if factor {
                assert_eq!(number(&server, CODES, member.id).await, 0);
            } else if !mail {
                assert_eq!(number(&server, CODES, member.id).await, 1);
            }
            let logged = "SELECT count(*) FROM activity_log WHERE user_id = $1
                AND action = 'password_reset' AND detail ? 'removed_second_factor'";
            assert_eq!(number(&server, logged, member.id).await, 1);
        }
    }
}

/// Attempts from everywhere make a login slower, except from where the user signs in.
#[tokio::test]
async fn an_account_is_never_closed() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let attempt = async |address: &str, password: &str| {
        let body = login(&person.email, password);
        let reply = server.call_from(address, "/api/login/", body).await;
        reply.status.as_u16()
    };
    assert_eq!(attempt(HOME, PASSWORD).await, 200);
    assert!(server.clock.sleeps().is_empty());
    // All that the account allows, and then more.
    for last in 0..100 {
        assert_eq!(attempt(&format!("203.0.113.{last}"), "wrong").await, 400);
        assert_eq!(server.clock.sleeps(), [1]);
    }
    let one_more = async |last: u8| {
        assert_eq!(attempt(&format!("203.0.113.{last}"), "wrong").await, 400);
        assert_eq!(server.clock.sleeps(), [5, 1]);
    };
    one_more(100).await;
    assert_eq!(attempt(ELSEWHERE, PASSWORD).await, 200);
    assert_eq!(server.clock.sleeps(), [5], "a new address is slowed down");
    // Takes the place that the right login gave back.
    assert_eq!(attempt("203.0.113.101", "wrong").await, 400);
    assert_eq!(server.clock.sleeps(), [1]);
    one_more(102).await;
    assert_eq!(attempt(HOME, PASSWORD).await, 200);
    assert!(server.clock.sleeps().is_empty(), "slower at home");
}

#[tokio::test]
async fn one_customer_counts_as_one() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let mut allowed = 0;
    for network in 0..100 {
        let address = format!("2001:db8:1:{network:x}::1");
        let body = login(&person.email, "wrong");
        let reply = server.call_from(&address, "/api/login/", body).await;
        allowed += i32::from(reply.status == 400);
    }
    assert_eq!(allowed, 40);
}

/// Someone who keeps a login of the account running does not stop the user.
#[tokio::test]
async fn a_running_login_only_blocks_its_own_address() {
    let server = Server::new(false).await;
    let person = server.person().await;
    server.clock.hold();
    let wrong = server.call_from(ELSEWHERE, "/api/login/", login(&person.email, "wrong"));
    let right = async {
        server.clock.until_asleep(1).await;
        let body = login(&person.email, PASSWORD);
        let right = server.call_from(HOME, "/api/login/", body).await;
        server.clock.release();
        right
    };
    let (wrong, right) = tokio::join!(wrong, right);
    wrong.expect(400);
    right.expect(200);
}

/// None of the old keys that were imported has a mask.
#[tokio::test]
async fn made_up_keys_do_not_stop_a_real_old_one() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let _only = server.empty_masks().await;
    let key = format!("phx_{}", random());
    let salt = b"posthog_personal_api_key";
    let hash = pbkdf2::pbkdf2_hmac_array::<sha2::Sha256, 32>(key.as_bytes(), salt, 260_000);
    use base64::Engine as _;
    let hash = base64::engine::general_purpose::STANDARD.encode(hash);
    let stored = format!("pbkdf2_sha256$260000$posthog_personal_api_key${hash}");
    server
        .stored_key(person.id, &stored, &["*"], None, None)
        .await;
    server.set_mask(person.id, "").await;
    let get = |address: &str, key: String| {
        let mut request = server.request(&As::Key(key), "GET", "/api/users/@me/");
        request
            .extensions_mut()
            .insert(crate::support::peer(address));
        server.send(request)
    };
    let full = tokio::sync::Notify::new();
    let flood = (0..60).map(|_| {
        let reply = get(ELSEWHERE, format!("phx_{}", random()));
        async {
            let reply = reply.await;
            // The first answer is a refusal. Those that are allowed wait for their check.
            full.notify_one();
            reply
        }
    });
    let real = async {
        full.notified().await;
        get(HOME, key.clone()).await
    };
    let (flood, real) = tokio::join!(futures::future::join_all(flood), real);
    assert_eq!(real.expect(200).body["id"], person.id);
    let refused = flood.iter().filter(|reply| reply.status == 429).count();
    assert_eq!(refused, 50);
    // Remembered: with a new hash it needs no slow check any more.
    get(ELSEWHERE, key).await.expect(200);
}

/// Rights that would stay after the key was found and removed.
#[tokio::test]
async fn keys_give_nothing_that_outlasts_them() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let (project, _) = server.project(organization, true, 1).await;
    server.second_factor(owner.id).await;
    let key = server.personal_key(owner.id, &["*"], None, None).await;
    let organization = format!("/api/organizations/{organization}/");
    let project = format!("/api/projects/{project}/");
    let invites = format!("{organization}invites/");
    let members = format!("{project}members/{}/", member.uuid);
    let invite = json!({ "target_email": format!("{}@example.com", random()) });
    for (method, path, body, key_status, session_status) in [
        ("PUT", &members, json!({ "is_admin": true }), 403, 204),
        ("PUT", &members, json!({ "is_admin": false }), 403, 204),
        ("PATCH", &project, json!({ "is_private": false }), 403, 200),
        ("PATCH", &project, json!({ "is_private": true }), 200, 200),
        ("PATCH", &project, json!({ "name": "x" }), 200, 200),
        ("POST", &invites, invite, 403, 201),
        (
            "PATCH",
            &organization,
            json!({ "enforce_2fa": true }),
            403,
            200,
        ),
        (
            "PATCH",
            &organization,
            json!({ "enforce_2fa": false }),
            403,
            200,
        ),
        ("PATCH", &organization, json!({ "name": "x" }), 200, 200),
    ] {
        for (who, status) in [(&key, key_status), (&owner.cookie, session_status)] {
            let reply = server.call(who, method, path, body.clone()).await;
            assert_eq!(
                reply.status, status,
                "{method} {path} {body}: {}",
                reply.body
            );
        }
    }
}

#[tokio::test]
async fn deleting_an_organisation_while_keys_are_made() {
    let server = Server::new(false).await;
    for _ in 0..10 {
        let organization = server.organization().await;
        let owner = server.member(organization, 15).await;
        let used = "UPDATE users u SET last_organization_id = m.organization_id
            FROM organization_members m WHERE m.user_id = u.id AND u.id = $1";
        run(&server, used, owner.id).await;
        let path = format!("/api/organizations/{organization}/");
        let delete = server.call(&owner.cookie, "DELETE", &path, Value::Null);
        let new = json!({ "label": "x", "scopes": ["*"] });
        let keys = (0..6).map(|_| {
            let path = "/api/personal_api_keys/";
            server.post(&owner.cookie, path, new.clone())
        });
        let (deleted, made) = tokio::join!(delete, futures::future::join_all(keys));
        deleted.expect(204);
        for reply in made {
            reply.expect(201);
        }
    }
}

/// The user turns the second factor on while someone signs in with the password.
#[tokio::test]
async fn second_factor_turned_on_during_a_login() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let sign_in = || server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    sign_in().await.expect(200);
    let mut db = server.pool.begin().await.unwrap();
    for query in [
        "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
        "INSERT INTO totp_devices (user_id, encrypted_secret, confirmed_at)
         VALUES ($1, 'x', now())",
    ] {
        let query = sqlx::query(query).bind(person.id);
        query.execute(&mut *db).await.unwrap();
    }
    let reply = server.while_locked(db, sign_in()).await;
    let who = As::Cookie(reply.cookie().unwrap());
    server.get(&who, "/api/users/@me/").await.expect(401);
    assert_eq!(reply.expect(401).code(), "2fa_required");
}

#[tokio::test]
async fn wrong_codes_of_others_do_not_block_the_user() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let codes: Vec<String> = (0..15).map(|n| format!("aaaaa-{n:05}")).collect();
    let codes: Vec<&str> = codes.iter().map(String::as_str).collect();
    server.backup_codes(person.id, &codes).await;
    server.second_factor(person.id).await;
    let send = async |address: &str, token: &str| {
        let pending = server.pending(person.id).await;
        let mut request = server.request(&pending, "POST", "/api/login/token/");
        request
            .extensions_mut()
            .insert(crate::support::peer(address));
        let headers = request.headers_mut();
        headers.insert("content-type", "application/json".parse().unwrap());
        *request.body_mut() = json!({ "token": token }).to_string().into();
        server.send(request).await.status.as_u16()
    };
    for _ in 0..10 {
        assert_eq!(send(ELSEWHERE, "000000").await, 400);
    }
    assert_eq!(send(ELSEWHERE, "000000").await, 429);
    // More than the limit, but all of them right.
    for code in codes {
        assert_eq!(send(HOME, code).await, 200);
    }
}

#[tokio::test]
async fn unreadable_settings_can_be_repaired() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let strange = "UPDATE teams SET settings = '{\"x\": 1e400}', test_account_filters = '[1e400]',
        app_urls = '{https://a.example,NULL}', drop_events_older_than = 'infinity' WHERE id = $1";
    run(&server, strange, teams[0]).await;
    let path = format!("/api/environments/{}/", teams[0]);
    let shown = server.get(&owner.cookie, &path).await.expect(200).body;
    assert_eq!(shown["settings"], json!({}));
    let patch = |body| server.call(&owner.cookie, "PATCH", &path, body);
    patch(json!({ "name": "y" })).await.expect(200);
    let reset = format!("{path}reset_token/");
    let reset = server.call(&owner.cookie, "PATCH", &reset, Value::Null);
    reset.await.expect(200);
    // Nobody has changed these, so they are still there.
    let kept = "SELECT count(*) FROM teams WHERE id = $1 AND settings::text LIKE '%0000%'
        AND test_account_filters::text LIKE '%0000%' AND NOT isfinite(drop_events_older_than)";
    assert_eq!(number(&server, kept, teams[0]).await, 1);
    let repair = json!({ "settings": { "y": 1 }, "test_account_filters": [] });
    let repaired = patch(repair).await.expect(200).body;
    assert_eq!(repaired["settings"], json!({ "y": 1 }));
    assert_eq!(number(&server, kept, teams[0]).await, 0);
}

// Bugs that were planted and that no test noticed.

#[tokio::test]
async fn sessions_end() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let left = "SELECT extract(epoch FROM max(expires_at) - now())::bigint FROM sessions
        WHERE user_id = $1";
    server.second_factor(person.id).await;
    run(
        &server,
        "DELETE FROM sessions WHERE user_id = $1",
        person.id,
    )
    .await;
    let first = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    first.await.expect(401);
    let minutes = number(&server, left, person.id).await / 60;
    assert!(
        (5..=15).contains(&minutes),
        "a half-finished login lasts {minutes} minutes"
    );

    // In use for 89 days: one day is left, not two weeks.
    run(
        &server,
        "DELETE FROM sessions WHERE user_id = $1",
        person.id,
    )
    .await;
    let who = server.session(person.id).await;
    let old = "UPDATE sessions SET created_at = now() - interval '89 days',
        last_seen_at = now() - interval '1 hour' WHERE user_id = $1";
    run(&server, old, person.id).await;
    server.get(&who, "/api/users/@me/").await.expect(200);
    let hours = number(&server, left, person.id).await / 3600;
    assert!((22..=24).contains(&hours), "{hours} hours are left");
}

#[tokio::test]
async fn other_sites_cannot_use_a_link() {
    let server = Server::new(false).await;
    for path in ["/api/reset/complete/", "/api/reset/check/"] {
        for (origin, status) in [("http://evil.example", 403), (ORIGIN, 400)] {
            let body = json!({ "token": "x", "password": NEW });
            let request = axum::http::Request::post(path)
                .header("origin", origin)
                .header("content-type", "application/json")
                .body(body.to_string().into());
            let reply = server.send(request.unwrap()).await;
            assert_eq!(reply.status, status, "{path} from {origin}");
        }
    }
}

#[tokio::test]
async fn only_admins_of_the_organisation_delete_projects() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let admin = server.member(organization, 8).await;
    let member = server.member(organization, 1).await;
    let (project, teams) = server.project(organization, true, 2).await;
    server
        .project_member(organization, project, member.id, true)
        .await;
    let environment = format!("/api/environments/{}/", teams[1]);
    let project = format!("/api/projects/{project}/");
    for (who, status) in [(&member.cookie, 403), (&admin.cookie, 204)] {
        for path in [&environment, &project] {
            let reply = server.call(who, "DELETE", path, Value::Null).await;
            assert_eq!(reply.status, status, "{path}");
        }
    }
}

#[tokio::test]
async fn guessing_invites_is_limited() {
    for method in ["GET", "POST"] {
        let server = Server::new(false).await;
        let mut tries = 0;
        loop {
            let mut request = server.request(&As::Nobody, method, "/api/signup/lwrong/");
            request.extensions_mut().insert(crate::support::peer(HOME));
            let headers = request.headers_mut();
            headers.insert("content-type", "application/json".parse().unwrap());
            *request.body_mut() = json!({ "password": NEW }).to_string().into();
            let status = server.send(request).await.status;
            if status == 429 {
                break;
            }
            assert_eq!(status, 404);
            tries += 1;
            assert!(tries <= 50, "{method} has no limit");
        }
        assert_eq!(tries, 50);
    }
}

#[tokio::test]
async fn only_who_manages_the_instance_creates_organisations() {
    let server = Server::new(false).await;
    let owner = server.member(server.organization().await, 15).await;
    let new = json!({ "name": "Mine" });
    let path = "/api/organizations/";
    server
        .post(&owner.cookie, path, new.clone())
        .await
        .expect(403);
    let staff = "UPDATE users SET is_instance_admin = true WHERE id = $1";
    run(&server, staff, owner.id).await;
    server.post(&owner.cookie, path, new).await.expect(201);
}

#[tokio::test]
async fn codes_of_other_times_are_refused() {
    let server = Server::new(false).await;
    for (shift, status) in [(-2, 400), (0, 200)] {
        let person = server.person().await;
        let secret = server.second_factor(person.id).await;
        let pending = server.pending(person.id).await;
        let body = json!({ "token": code(&secret, shift) });
        let reply = server.post(&pending, "/api/login/token/", body).await;
        assert_eq!(reply.status, status, "{shift} steps away");
    }
}

#[tokio::test]
async fn the_log_has_no_addresses() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let member = server.member(organization, 1).await;
    let invited = format!("{}@example.com", random());
    let path = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": invited });
    server.post(&owner.cookie, &path, invite).await.expect(201);
    let token = link_token(&server.mail_to(&invited).await.text);
    let accept = json!({ "password": PASSWORD });
    let accept = server.post(&As::Nobody, &format!("/api/signup/{token}/"), accept);
    accept.await.expect(201);
    let path = format!(
        "/api/organizations/{organization}/members/{}/password_reset/",
        member.uuid
    );
    server
        .post(&owner.cookie, &path, Value::Null)
        .await
        .expect(200);
    let texts: Vec<String> = sqlx::query_scalar(
        "SELECT concat_ws(' ', scope, item_id, action, detail) FROM activity_log
         WHERE organization_id = $1",
    )
    .bind(organization)
    .fetch_all(&server.pool)
    .await
    .unwrap();
    assert!(texts.len() >= 3);
    for text in texts {
        assert!(!text.contains('@') && !text.contains(&token), "{text}");
    }
}

/// Instance admins have no access to the data of other organisations, so they must not
/// get into the accounts that do.
#[tokio::test]
async fn an_instance_admin_resets_nobody_of_another_organisation() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let staff = server.member(organization, 15).await;
    let make = "UPDATE users SET is_instance_admin = true WHERE id = $1";
    run(&server, make, staff.id).await;
    let guest = server.member(organization, 1).await;
    let ask = async |whom: Uuid| {
        let path = format!("/api/organizations/{organization}/members/{whom}/password_reset/");
        let reply = server.post(&staff.cookie, &path, Value::Null).await;
        reply.status.as_u16()
    };
    let token = reset_link(&server, organization, &staff, &guest).await;
    server.join(server.organization().await, &guest, 1).await;
    assert_eq!(ask(guest.uuid).await, 403);
    // The link from before does not work either.
    complete(&server, &token, json!({})).await.expect(400);
    let stranger = server.member(server.organization().await, 1).await;
    assert_eq!(ask(stranger.uuid).await, 404);
}
