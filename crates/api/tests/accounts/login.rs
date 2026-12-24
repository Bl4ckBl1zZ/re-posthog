//! Set-up, sign-up, login, second factor, passwords and sessions.

use axum::http::{Request, header};
use serde_json::{Value, json};

use crate::support::{As, ORIGIN, PASSWORD, Server, code, fast_hash, link_token, login, random};

const NEW: &str = "another good password";

/// A server without any user, in a Postgres schema of its own.
pub async fn empty_server(signup_enabled: bool, mail: bool) -> (Server, String) {
    let mut context = app_core::testing::context();
    let schema = format!("setup_{}", random());
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&context.postgres)
        .await
        .unwrap();
    let options = context.postgres.connect_options().as_ref().clone();
    context.postgres =
        sqlx::PgPool::connect_lazy_with(options.options([("search_path", schema.as_str())]));
    let mut config = (*context.config).clone();
    config.signup_enabled = signup_enabled;
    context.config = config.into();
    (Server::with(context, mail).await, schema)
}

pub async fn drop_schema(server: Server, schema: String) {
    let drop = format!("DROP SCHEMA {schema} CASCADE");
    let done = sqlx::query(sqlx::AssertSqlSafe(drop)).execute(&server.pool);
    done.await.unwrap();
}

pub fn sign_up(email: &str) -> Value {
    json!({ "email": email, "name": "Ada", "password": PASSWORD, "organization_name": "Acme Ltd" })
}

#[tokio::test]
async fn set_up_works_once_even_at_the_same_time() {
    let (server, schema) = empty_server(false, false).await;
    let before = server.get(&As::Nobody, "/_preflight/").await.expect(200);
    assert_eq!(before.body["initiated"], false);
    assert_eq!(before.body["can_sign_up"], true);
    assert_eq!(before.body["email_service_available"], false);
    for (field, value) in [
        ("email", json!("x")),
        ("password", json!("short")),
        ("password", json!("password")),
        ("organization_name", json!("")),
        ("name", json!("a\nb")),
    ] {
        let mut body = sign_up("ada@example.com");
        body[field] = value;
        let reply = server.post(&As::Nobody, "/api/signup/", body).await;
        assert_eq!(reply.expect(400).body["attr"], field);
    }

    let try_one = |email| server.post(&As::Nobody, "/api/signup/", sign_up(email));
    let (a, b) = tokio::join!(try_one("ada@example.com"), try_one("bob@example.com"));
    let mut statuses = [a.status.as_u16(), b.status.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 403]);
    let winner = if a.status == 201 { a } else { b };
    let who = As::Cookie(winner.cookie().unwrap());
    let me = server.get(&who, "/api/users/@me/").await.expect(200).body;
    assert_eq!(me["is_staff"], true);
    assert_eq!(me["organization"]["name"], "Acme Ltd");
    assert_eq!(me["organization"]["slug"], "acme-ltd");
    assert_eq!(me["organization"]["membership_level"], 15);
    let project = &me["organization"]["projects"][0];
    assert_eq!(project["name"], "Default project");
    assert_eq!(project["id"], me["team"]["id"]);
    assert_eq!(project["api_token"], me["team"]["api_token"]);
    try_one("eve@example.com").await.expect(403);
    let after = server.get(&As::Nobody, "/_preflight/").await.body;
    assert_eq!(
        (&after["initiated"], &after["can_sign_up"]),
        (&json!(true), &json!(false))
    );
    drop_schema(server, schema).await;
}

#[tokio::test]
async fn open_sign_up_gives_an_own_organisation_and_no_more() {
    let (server, schema) = empty_server(true, false).await;
    let send = |email| server.post(&As::Nobody, "/api/signup/", sign_up(email));
    let first = As::Cookie(send("ada@example.com").await.expect(201).cookie().unwrap());
    let second = As::Cookie(send("bob@example.com").await.expect(201).cookie().unwrap());
    let same = send("BOB@example.com").await.expect(400);
    assert_eq!(same.code(), "account_exists");
    let first = server.get(&first, "/api/users/@me/").await.body;
    let me = server.get(&second, "/api/users/@me/").await.body;
    assert_eq!(
        (&first["is_staff"], &me["is_staff"]),
        (&json!(true), &json!(false))
    );
    assert_ne!(first["organization"]["slug"], me["organization"]["slug"]);
    let path = format!(
        "/api/projects/{}/",
        first["organization"]["projects"][0]["id"]
    );
    server.get(&second, &path).await.expect(404);
    drop_schema(server, schema).await;
}

#[tokio::test]
async fn sign_up_sends_a_link_to_confirm_the_address() {
    let (server, schema) = empty_server(false, true).await;
    let made = server.post(&As::Nobody, "/api/signup/", sign_up("ada@example.com"));
    let who = As::Cookie(made.await.expect(201).cookie().unwrap());
    let mail = server.mail_to("ada@example.com").await;
    assert!(mail.text.contains(&format!("{ORIGIN}/verify_email/")));
    let token = json!({ "token": link_token(&mail.text) });
    let confirm = server.post(&who, "/api/users/@me/verify_email/", token);
    confirm.await.expect(200);
    let me = server.get(&who, "/api/users/@me/").await.body;
    assert_eq!(me["is_email_verified"], true);
    drop_schema(server, schema).await;
}

#[tokio::test]
async fn login_and_logout() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let email = format!(" {} ", person.email.to_uppercase());
    let reply = server.post(&As::Nobody, "/api/login/", login(&email, PASSWORD));
    let reply = reply.await.expect(200);
    let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("; HttpOnly; SameSite=Lax;"), "{cookie}");
    let who = As::Cookie(reply.cookie().unwrap());
    let me = server.get(&who, "/api/users/@me/").await.expect(200);
    assert_eq!(me.body["email"], json!(person.email));
    assert!(me.body.get("password_hash").is_none());

    // The Django hash was replaced, and the new one works as well.
    let stored = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1");
    let stored: String = stored
        .bind(person.id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert!(stored.starts_with("$argon2id$"), "{stored}");
    let again = server.post(&who, "/api/login/", login(&person.email, PASSWORD));
    let again = As::Cookie(again.await.expect(200).cookie().unwrap());
    // The session that the browser had is gone.
    server.get(&who, "/api/users/@me/").await.expect(401);

    let out = server.post(&again, "/api/logout/", Value::Null).await;
    let out = out.expect(200);
    assert!(
        out.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    server.get(&again, "/api/users/@me/").await.expect(401);
}

#[tokio::test]
async fn https_cookies_are_secure() {
    let mut context = app_core::testing::context();
    let mut config = (*context.config).clone();
    config.public_url = "https://a.example".into();
    context.config = config.into();
    let server = Server::with(context, false).await;
    let person = server.person().await;
    let reply = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    let reply = reply.await.expect(200);
    let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("__Host-session="), "{cookie}");
    assert!(cookie.ends_with("; Secure"), "{cookie}");
}

#[tokio::test]
async fn failed_logins_all_look_the_same() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let inactive = server.person().await;
    let without = server.person().await;
    for query in [
        (
            "UPDATE users SET is_active = false WHERE id = $1",
            inactive.id,
        ),
        (
            "UPDATE users SET password_hash = '!abc' WHERE id = $1",
            without.id,
        ),
    ] {
        let update = sqlx::query(query.0).bind(query.1);
        update.execute(&server.pool).await.unwrap();
    }
    let mut replies = Vec::new();
    for (email, password) in [
        (person.email.as_str(), "wrong"),
        (person.email.as_str(), ""),
        ("nobody@example.com", PASSWORD),
        ("not an address", PASSWORD),
        ("nul\0@example.com", PASSWORD),
        (inactive.email.as_str(), PASSWORD),
        (without.email.as_str(), PASSWORD),
        (without.email.as_str(), "!abc"),
    ] {
        let reply = server.post(&As::Nobody, "/api/login/", login(email, password));
        let reply = reply.await.expect(400);
        assert!(reply.cookie().is_none());
        assert_eq!(reply.code(), "invalid_credentials");
        replies.push(reply.body);
    }
    assert!(replies.iter().all(|body| *body == replies[0]));
}

#[tokio::test]
async fn failed_logins_take_the_same_time() {
    let context = app_core::testing::context();
    let server = Server::with(context, false).await;
    let accounts = app_api::accounts::Accounts::new(
        server.pool.clone(),
        &server.context.config,
        server.context.secrets.clone(),
    );
    // With the real clock.
    let router = app_api::router(Some(server.context.clone()))
        .layer(axum::Extension(std::sync::Arc::new(accounts.unwrap())));
    let server = Server { router, ..server };
    let person = server.person().await;
    for email in [person.email.as_str(), "nobody@example.com"] {
        let start = std::time::Instant::now();
        let reply = server.post(&As::Nobody, "/api/login/", login(email, "wrong"));
        reply.await.expect(400);
        assert!(start.elapsed() >= std::time::Duration::from_secs(1));
    }
}

#[tokio::test]
async fn logins_are_limited_per_account() {
    let server = Server::new(false).await;
    let victim = server.person().await;
    let attempt = async |email: &str, password: &str| {
        let reply = server.post(&As::Nobody, "/api/login/", login(email, password));
        reply.await.status.as_u16()
    };
    let unknown = format!("{}@example.com", random());
    for email in [victim.email.as_str(), unknown.as_str()] {
        for _ in 0..20 {
            assert_eq!(attempt(email, "wrong").await, 400);
        }
        assert_eq!(attempt(email, "wrong").await, 429);
        assert_eq!(attempt(&email.to_uppercase(), PASSWORD).await, 429);
    }
    // Others are not affected.
    assert_eq!(attempt(&server.person().await.email, PASSWORD).await, 200);
}

#[tokio::test]
async fn requests_are_limited_per_address() {
    let mut context = app_core::testing::context();
    let mut config = (*context.config).clone();
    config.trusted_proxies = 1;
    context.config = config.into();
    let server = Server::with(context, false).await;
    let attempt = async |address: &str| {
        // The client can only add addresses in front.
        let forwarded = format!("{}, {address}", random());
        let request = Request::post("/api/reset/complete/")
            .header("x-forwarded-for", forwarded)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({ "token": "x", "password": NEW }).to_string().into());
        server.send(request.unwrap()).await.status.as_u16()
    };
    for _ in 0..20 {
        assert_eq!(attempt("2001:db8::1").await, 400);
    }
    assert_eq!(attempt("2001:db8::2").await, 429);
    assert_eq!(attempt("192.0.2.1").await, 400);
}

/// All come from the end of the tunnel, and each counts for itself all the same. Who gets around
/// the tunnel cannot take the address of others.
#[tokio::test]
async fn requests_are_limited_per_address_behind_a_tunnel() {
    let mut context = app_core::testing::context();
    let mut config = (*context.config).clone();
    config.trusted_proxies = 1;
    config.client_ip_header = Some("CF-Connecting-IP".parse().unwrap());
    context.config = config.into();
    let server = Server::with(context, false).await;
    let attempt = async |sender: &str, told: &str| {
        let request = Request::post("/api/reset/complete/")
            .header("x-forwarded-for", sender)
            .header("cf-connecting-ip", told)
            .header(header::CONTENT_TYPE, "application/json")
            .body(json!({ "token": "x", "password": NEW }).to_string().into());
        server.send(request.unwrap()).await.status.as_u16()
    };
    for _ in 0..20 {
        assert_eq!(attempt("10.0.1.5", "192.0.2.1").await, 400);
    }
    assert_eq!(attempt("10.0.1.5", "192.0.2.1").await, 429);
    assert_eq!(attempt("10.0.1.5", "192.0.2.2").await, 400);
    for n in 0..20 {
        let told = format!("192.0.2.{}", 100 + n);
        assert_eq!(attempt("203.0.113.9", &told).await, 400);
    }
    assert_eq!(attempt("203.0.113.9", "192.0.2.200").await, 429);
}

#[tokio::test]
async fn bodies_must_be_json() {
    let server = Server::new(false).await;
    for (kind, body, expected) in [
        ("text/plain", "{}", "unsupported_media_type"),
        (
            "application/x-www-form-urlencoded",
            "email=a",
            "unsupported_media_type",
        ),
        ("application/json", "{", "parse_error"),
        ("application/json; charset=utf-8", "{}", "required"),
    ] {
        let request = Request::post("/api/login/")
            .header(header::CONTENT_TYPE, kind)
            .header(header::ORIGIN, ORIGIN)
            .body(body.into());
        let reply = server.send(request.unwrap()).await.expect(400);
        assert_eq!(reply.code(), expected, "{kind}");
    }
}

/// Signs in with the password and returns the cookie for the second step.
async fn first_step(server: &Server, email: &str) -> As {
    let reply = server.post(&As::Nobody, "/api/login/", login(email, PASSWORD));
    let reply = reply.await.expect(401);
    assert_eq!(reply.code(), "2fa_required");
    As::Cookie(reply.cookie().unwrap())
}

#[tokio::test]
async fn second_factor() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let other = server.session(person.id).await;
    let me = |path: &str| format!("/api/users/@me/{path}/");
    let password = json!({ "current_password": PASSWORD });
    let early = server.post(
        &person.cookie,
        &me("two_factor_validate"),
        json!({ "token": "1" }),
    );
    assert_eq!(early.await.expect(400).code(), "setup_expired");
    let none = server.post(
        &person.cookie,
        &me("two_factor_backup_codes"),
        password.clone(),
    );
    assert_eq!(none.await.expect(400).code(), "2fa_not_enabled");

    let setup = server.post(
        &person.cookie,
        &me("two_factor_start_setup"),
        password.clone(),
    );
    let setup = setup.await.expect(200).body;
    let secret = unbase32(setup["secret"].as_str().unwrap());
    let link = setup["otpauth_url"].as_str().unwrap();
    assert!(link.starts_with("otpauth://totp/") && link.contains("%40example.com?secret="));
    // It does not count before it is confirmed.
    let status = server.get(&person.cookie, &me("two_factor_status")).await;
    assert_eq!(status.expect(200).body["is_enabled"], false);
    let wrong = server.post(
        &person.cookie,
        &me("two_factor_validate"),
        json!({ "token": "12345" }),
    );
    wrong.await.expect(400);
    let first = code(&secret, 0);
    let confirm = json!({ "token": first });
    let codes = server.post(&person.cookie, &me("two_factor_validate"), confirm);
    let codes = codes.await.expect(200).body["backup_codes"].clone();
    assert_eq!(codes.as_array().unwrap().len(), 10);
    server.get(&other, "/api/users/@me/").await.expect(401);
    server
        .get(&person.cookie, "/api/users/@me/")
        .await
        .expect(200);
    let twice = server.post(
        &person.cookie,
        &me("two_factor_start_setup"),
        password.clone(),
    );
    twice.await.expect(409);

    // The cookie of the first step opens nothing.
    let pending = first_step(&server, &person.email).await;
    server.get(&pending, "/api/users/@me/").await.expect(401);
    let token = async |who: &As, token: &str| {
        server
            .post(who, "/api/login/token/", json!({ "token": token }))
            .await
    };
    // The code that confirmed the setup is used up.
    assert_eq!(
        token(&pending, &first).await.expect(400).code(),
        "2fa_invalid"
    );
    let next = code(&secret, 1);
    let full = As::Cookie(token(&pending, &next).await.expect(200).cookie().unwrap());
    server.get(&full, "/api/users/@me/").await.expect(200);
    token(&pending, &next).await.expect(401);
    token(&As::Nobody, &next).await.expect(403);
    let pending = first_step(&server, &person.email).await;
    token(&pending, &next).await.expect(400);
    let backup = codes[0].as_str().unwrap();
    let backup = backup.to_uppercase().replace('-', " ");
    token(&pending, &backup).await.expect(200);
    let pending = first_step(&server, &person.email).await;
    token(&pending, &backup).await.expect(400);

    let renewed = server.post(&full, &me("two_factor_backup_codes"), password.clone());
    let renewed = renewed.await.expect(200).body["backup_codes"].clone();
    token(&pending, codes[1].as_str().unwrap())
        .await
        .expect(400);
    token(&pending, renewed[0].as_str().unwrap())
        .await
        .expect(200);
    let status = server.get(&full, &me("two_factor_status")).await.body;
    assert_eq!(
        status,
        json!({ "is_enabled": true, "backup_codes_remaining": 9 })
    );

    for path in ["two_factor_disable", "two_factor_backup_codes"] {
        let wrong = json!({ "current_password": "wrong" });
        server.post(&full, &me(path), wrong).await.expect(400);
        server
            .post(&As::Nobody, &me(path), password.clone())
            .await
            .expect(401);
        let elsewhere = format!("/api/users/{}/{path}/", server.person().await.uuid);
        server
            .post(&full, &elsewhere, password.clone())
            .await
            .expect(404);
    }
    server
        .post(&full, &me("two_factor_disable"), password)
        .await
        .expect(200);
    let plain = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    plain.await.expect(200);
}

fn unbase32(text: &str) -> Vec<u8> {
    let (mut buffer, mut bits, mut bytes) = (0u32, 0, Vec::new());
    for letter in text.bytes() {
        let value = match letter {
            b'A'..=b'Z' => letter - b'A',
            _ => letter - b'2' + 26,
        };
        buffer = (buffer << 5 | u32::from(value)) & 0xffff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits & 0xff) as u8);
        }
    }
    bytes
}

/// How many of several requests at the same time succeed.
async fn successes(
    replies: impl IntoIterator<Item = impl Future<Output = crate::support::Reply>>,
) -> usize {
    let replies = futures::future::join_all(replies).await;
    let good = replies.iter().filter(|reply| reply.status.is_success());
    for reply in &replies {
        assert!(!reply.status.is_server_error(), "{}", reply.body);
    }
    good.count()
}

#[tokio::test]
async fn a_code_works_once_even_at_the_same_time() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let secret = server.second_factor(person.id).await;
    let backup = server
        .context
        .secrets
        .code_hash(app_core::ids::UserId(person.id), "abcd efgh");
    sqlx::query("INSERT INTO backup_codes (user_id, code_hash) VALUES ($1, $2)")
        .bind(person.id)
        .bind(backup)
        .execute(&server.pool)
        .await
        .unwrap();
    // `abcdefgh` as in a code from PostHog.
    for token in ["abcdefgh".to_owned(), code(&secret, 0)] {
        let mut pending = Vec::new();
        for _ in 0..4 {
            pending.push(first_step(&server, &person.email).await);
        }
        let body = json!({ "token": token });
        let tries = pending
            .iter()
            .map(|who| server.post(who, "/api/login/token/", body.clone()));
        assert_eq!(successes(tries).await, 1);
    }
}

#[tokio::test]
async fn codes_are_limited() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let secret = server.second_factor(person.id).await;
    let pending = first_step(&server, &person.email).await;
    let send =
        |token: String| server.post(&pending, "/api/login/token/", json!({ "token": token }));
    for _ in 0..10 {
        send("x".into()).await.expect(400);
    }
    send(code(&secret, 0)).await.expect(429);
}

#[tokio::test]
async fn password_reset_by_mail() {
    let server = Server::new(true).await;
    let person = server.person().await;
    let ask = |email: &str| server.post(&As::Nobody, "/api/reset/", json!({ "email": email }));
    let known = ask(&person.email).await.expect(200);
    let unknown = ask("nobody@example.com").await.expect(200);
    assert_eq!(known.body, unknown.body);
    ask("x").await.expect(400);
    let mail = server.mail_to(&person.email).await;
    assert!(mail.text.contains(&format!("{ORIGIN}/reset/")));
    let token = link_token(&mail.text);
    let complete = |token: &str, password: &str| {
        let body = json!({ "token": token, "password": password });
        server.post(&As::Nobody, "/api/reset/complete/", body)
    };
    complete(&token, "short").await.expect(400);
    complete(&token, "password").await.expect(400);
    assert_eq!(
        complete("wrong", NEW).await.expect(400).code(),
        "invalid_token"
    );
    let tries = (0..4).map(|_| complete(&token, NEW));
    assert_eq!(successes(tries).await, 1);
    server
        .get(&person.cookie, "/api/users/@me/")
        .await
        .expect(401);
    let old = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    old.await.expect(400);
    let new = server.post(&As::Nobody, "/api/login/", login(&person.email, NEW));
    let who = As::Cookie(new.await.expect(200).cookie().unwrap());
    let me = server.get(&who, "/api/users/@me/").await.body;
    assert_eq!(me["is_email_verified"], true);

    ask(&person.email).await.expect(200);
    ask(&person.email).await.expect(200);
    ask(&person.email).await.expect(429);
}

#[tokio::test]
async fn two_reset_links_of_one_user_at_the_same_time() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let person = server.member(organization, 1).await;
    let path = format!(
        "/api/organizations/{organization}/members/{}/password_reset/",
        person.uuid
    );
    for _ in 0..5 {
        let mut tokens = Vec::new();
        for _ in 0..3 {
            let link = server
                .post(&owner.cookie, &path, Value::Null)
                .await
                .expect(200);
            tokens.push(link_token(link.body["link"].as_str().unwrap()));
        }
        let tries = tokens.iter().map(|token| {
            let body = json!({ "token": token, "password": NEW });
            server.post(&As::Nobody, "/api/reset/complete/", body)
        });
        // The first one makes the others useless.
        assert_eq!(successes(tries).await, 1);
    }
}

#[tokio::test]
async fn expired_links() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let person = server.member(organization, 1).await;
    let path = format!(
        "/api/organizations/{organization}/members/{}/password_reset/",
        person.uuid
    );
    let link = server
        .post(&owner.cookie, &path, Value::Null)
        .await
        .expect(200);
    let token = link_token(link.body["link"].as_str().unwrap());
    let expire = "UPDATE one_time_tokens SET expires_at = now() WHERE user_id = $1";
    let expire = sqlx::query(expire).bind(person.id);
    expire.execute(&server.pool).await.unwrap();
    let body = json!({ "token": token, "password": NEW });
    let reply = server.post(&As::Nobody, "/api/reset/complete/", body).await;
    assert_eq!(reply.expect(400).code(), "invalid_token");

    let job = &app_api::accounts::jobs()[0];
    let stop = tokio_util::sync::CancellationToken::new();
    job.run(&server.context, json!({}), stop).await.unwrap();
    let left = sqlx::query_scalar("SELECT count(*) FROM one_time_tokens WHERE user_id = $1");
    let left: i64 = left.bind(person.id).fetch_one(&server.pool).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn password_change_ends_other_sessions() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let other = server.session(person.id).await;
    let change = |current: &str| {
        let body = json!({ "password": NEW, "current_password": current });
        server.call(&person.cookie, "PATCH", "/api/users/@me/", body)
    };
    assert_eq!(
        change("wrong").await.expect(400).body["attr"],
        "current_password"
    );
    server.get(&other, "/api/users/@me/").await.expect(200);
    change(PASSWORD).await.expect(200);
    server.get(&other, "/api/users/@me/").await.expect(401);
    server
        .get(&person.cookie, "/api/users/@me/")
        .await
        .expect(200);
    let new = server.post(&As::Nobody, "/api/login/", login(&person.email, NEW));
    new.await.expect(200);
}

/// A login with the old password must not survive a change at the same time.
#[tokio::test]
async fn login_during_a_password_change() {
    let server = Server::new(false).await;
    for _ in 0..5 {
        let person = server.person().await;
        let body = json!({ "password": NEW, "current_password": PASSWORD });
        let change = server.call(&person.cookie, "PATCH", "/api/users/@me/", body);
        let old = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
        let (change, old) = tokio::join!(change, old);
        change.expect(200);
        if let Some(cookie) = old.cookie() {
            server
                .get(&As::Cookie(cookie), "/api/users/@me/")
                .await
                .expect(401);
        }
    }
}

#[tokio::test]
async fn an_old_hash_survives_logins_at_the_same_time() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let tries =
        (0..4).map(|_| server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD)));
    // Those that come while another one runs are refused.
    assert!(successes(tries).await >= 1);
    let again = server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    again.await.expect(200);
    assert!(fast_hash().starts_with("pbkdf2_sha256$"));
}

#[tokio::test]
async fn sessions() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let other = server.session(person.id).await;
    let path = "/api/users/@me/login_sessions/";
    let list = server.get(&person.cookie, path).await.expect(200).body;
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let current = list.iter().filter(|session| session["is_current"] == true);
    assert_eq!(current.count(), 1);
    let id = list.iter().find(|session| session["is_current"] == false);
    let id = id.unwrap()["id"].as_str().unwrap();
    let stranger = server.person().await;
    let one = format!("{path}{id}/");
    server
        .call(&stranger.cookie, "DELETE", &one, Value::Null)
        .await
        .expect(404);
    server.get(&other, "/api/users/@me/").await.expect(200);
    server
        .call(&person.cookie, "DELETE", &one, Value::Null)
        .await
        .expect(204);
    server.get(&other, "/api/users/@me/").await.expect(401);

    let third = server.session(person.id).await;
    let others = format!("{path}revoke_others/");
    server
        .post(&person.cookie, &others, Value::Null)
        .await
        .expect(200);
    server.get(&third, "/api/users/@me/").await.expect(401);
    server
        .get(&person.cookie, "/api/users/@me/")
        .await
        .expect(200);
}

#[tokio::test]
async fn profile() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let organization = server.organization().await;
    server.join(organization, &person, 1).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let elsewhere = server.organization().await;
    server.join(elsewhere, &person, 8).await;
    let (_, hidden) = server.project(server.organization().await, false, 1).await;
    let patch = |body| server.call(&person.cookie, "PATCH", "/api/users/@me/", body);
    let me = patch(json!({ "settings": { "theme": "dark", "x": 1 }, "is_staff": true }));
    assert_eq!(me.await.expect(200).body["is_staff"], false);
    let me =
        patch(json!({ "name": " Ada ", "settings": { "x": null }, "set_current_team": teams[0] }));
    let me = me.await.expect(200).body;
    assert_eq!(me["name"], "Ada");
    assert_eq!(me["settings"], json!({ "theme": "dark" }));
    assert_eq!(me["team"]["id"], teams[0]);
    assert_eq!(me["organization"]["id"], json!(organization));
    assert_eq!(me["organizations"].as_array().unwrap().len(), 2);
    let me = patch(json!({ "set_current_organization": elsewhere }))
        .await
        .expect(200)
        .body;
    assert_eq!(me["organization"]["id"], json!(elsewhere));
    patch(json!({ "set_current_team": hidden[0] }))
        .await
        .expect(400);
    patch(json!({ "settings": { "x": "\0" } }))
        .await
        .expect(400);
}
