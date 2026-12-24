//! Attacks that worked once, and checks that nothing else would miss.

use std::time::Duration;

use app_core::auth::Authorizer as _;
use app_core::ids::TeamId;
use app_core::teams::TeamDirectory as _;
use futures::StreamExt as _;
use futures::stream::FuturesUnordered;
use serde_json::json;

use crate::support::{As, PASSWORD, Server, link_token, login, random, reset_link, sha256_form};

const NEW: &str = "another good password";
const VICTIM: &str = "192.0.2.1";
const ATTACKER: &str = "198.51.100.1";

async fn run(server: &Server, query: &'static str, id: i64) {
    let query = sqlx::query(query).bind(id);
    query.execute(&server.pool).await.unwrap();
}

async fn reset(server: &Server, token: &str) -> crate::support::Reply {
    let body = json!({ "token": token, "password": NEW });
    server.post(&As::Nobody, "/api/reset/complete/", body).await
}

/// Someone makes an account for an address that is not theirs, and waits.
#[tokio::test]
async fn an_account_made_in_advance_keeps_nothing_unasked() {
    let server = Server::new(true).await;
    for verified in [false, true] {
        let victim = server.person().await;
        if verified {
            let verify = "UPDATE users SET email_verified_at = now() WHERE id = $1";
            run(&server, verify, victim.id).await;
        }
        server.personal_key(victim.id, &["*"], None, None).await;
        let ask = json!({ "email": victim.email });
        let ask = server.post(&As::Nobody, "/api/reset/", ask);
        ask.await.expect(200);
        let mail = server.mail_to(&victim.email).await;
        let reply = reset(&server, &link_token(&mail.text)).await;
        assert_eq!(reply.status, if verified { 200 } else { 400 });
    }
}

#[tokio::test]
async fn a_link_from_an_admin_keeps_no_old_key_unasked() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let victim = server.member(organization, 1).await;
    server.personal_key(victim.id, &["*"], None, None).await;
    let token = reset_link(&server, organization, &owner, &victim).await;
    let asked = reset(&server, &token).await.expect(400);
    assert_eq!(asked.code(), "choice_required");
}

#[tokio::test]
async fn an_unverified_account_cannot_join() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let person = server.person().await;
    let path = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": person.email });
    server.post(&owner.cookie, &path, invite).await.expect(201);
    let token = link_token(&server.mail_to(&person.email).await.text);
    let accept = format!("/api/signup/{token}/");
    let refused = server.post(&person.cookie, &accept, json!({})).await;
    assert_eq!(refused.expect(400).code(), "email_not_verified");
    let verify = "UPDATE users SET email_verified_at = now() WHERE id = $1";
    run(&server, verify, person.id).await;
    let joined = server.post(&person.cookie, &accept, json!({})).await;
    joined.expect(201);
}

#[tokio::test]
async fn a_reset_link_ends_with_the_rights_of_its_maker() {
    let server = Server::new(false).await;
    for change in [
        "nothing",
        "promoted",
        "removed",
        "demoted",
        "elsewhere",
        "staff",
        "inactive",
    ] {
        let organization = server.organization().await;
        server.member(organization, 15).await;
        let admin = server.member(organization, 8).await;
        let member = server.member(organization, 1).await;
        let token = reset_link(&server, organization, &admin, &member).await;
        let query = match change {
            "promoted" => "UPDATE organization_members SET level = 15 WHERE user_id = $1",
            "removed" => "DELETE FROM organization_members WHERE user_id = $1",
            "demoted" => "UPDATE organization_members SET level = 1 WHERE user_id = $1",
            "staff" => "UPDATE users SET is_instance_admin = true WHERE id = $1",
            "inactive" => "UPDATE users SET is_active = false WHERE id = $1",
            _ => "SELECT $1",
        };
        let whom = match change {
            "promoted" | "staff" => &member,
            _ => &admin,
        };
        run(&server, query, whom.id).await;
        if change == "elsewhere" {
            server.join(server.organization().await, &member, 15).await;
        }
        let reply = reset(&server, &token).await;
        let expected = if change == "nothing" { 200 } else { 400 };
        assert_eq!(reply.status, expected, "{change}: {}", reply.body);
    }
}

/// The password is changed after the login has checked the old one.
#[tokio::test]
async fn password_changed_during_a_login() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let mut db = server.pool.begin().await.unwrap();
    // The first statement of the login that waits is the one that makes the session.
    // A hash in the current format is not replaced before.
    let sign_in = || server.post(&As::Nobody, "/api/login/", login(&person.email, PASSWORD));
    sign_in().await.expect(200);
    sqlx::query("UPDATE users SET password_hash = '!' WHERE id = $1")
        .bind(person.id)
        .execute(&mut *db)
        .await
        .unwrap();
    let change = async {
        server.until_blocked(&mut db).await;
        db.commit().await.unwrap();
    };
    let (reply, ()) = tokio::join!(sign_in(), change);
    assert_eq!(reply.expect(400).code(), "invalid_credentials");
}

/// A reset ends the sessions of the user while one of them accepts an invite.
#[tokio::test]
async fn joining_needs_the_session_until_the_end() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let person = server.person().await;
    let path = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": person.email });
    let invite = server.post(&owner.cookie, &path, invite).await.expect(201);
    let token = link_token(invite.body["invite_link"].as_str().unwrap());
    let mut db = server.pool.begin().await.unwrap();
    for query in [
        "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
        "DELETE FROM sessions WHERE user_id = $1",
    ] {
        let query = sqlx::query(query).bind(person.id);
        query.execute(&mut *db).await.unwrap();
    }
    let accept = server.post(&person.cookie, &format!("/api/signup/{token}/"), json!({}));
    let change = async {
        server.until_blocked(&mut db).await;
        db.commit().await.unwrap();
    };
    let (reply, ()) = tokio::join!(accept, change);
    reply.expect(401);
}

#[tokio::test]
async fn a_strange_row_does_not_stop_the_lookup() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let token = server.token(teams[0]).await;
    let strange =
        "UPDATE teams SET app_urls = '{https://a.example,NULL}', settings = '{\"x\": 1e400}',
        drop_events_older_than = 'infinity' WHERE id = $1";
    run(&server, strange, teams[0]).await;
    let team = server.accounts.by_token(&token).await.unwrap().unwrap();
    assert_eq!(team.app_urls, ["https://a.example"]);
    assert_eq!(team.settings, json!({}));
    assert_eq!(team.drop_events_older_than_seconds, None);
    assert!(
        server
            .accounts
            .by_id(TeamId(teams[0]))
            .await
            .unwrap()
            .is_some()
    );
    run(
        &server,
        "UPDATE teams SET settings = '{}' WHERE id = $1",
        teams[0],
    )
    .await;
    let path = format!("/api/environments/{}/", teams[0]);
    server.get(&owner.cookie, &path).await.expect(200);
}

#[tokio::test]
async fn a_new_token_is_known_after_a_second() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    let token = format!("phc_{}", random());
    assert!(server.accounts.by_token(&token).await.unwrap().is_none());
    sqlx::query("UPDATE teams SET api_token = $2 WHERE id = $1")
        .bind(teams[0])
        .bind(&token)
        .execute(&server.pool)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(server.accounts.by_token(&token).await.unwrap().is_some());
}

#[tokio::test]
async fn without_an_address_all_share_one_limit() {
    let server = Server::new(false).await;
    for _ in 0..20 {
        reset(&server, "x").await.expect(400);
    }
    reset(&server, "x").await.expect(429);
}

fn try_login<'a>(
    server: &'a Server,
    email: &str,
    password: &str,
    address: &str,
) -> impl Future<Output = u16> + use<'a> {
    let reply = server.call_from(address, "/api/login/", login(email, password));
    async { reply.await.status.as_u16() }
}

#[tokio::test]
async fn nobody_can_lock_someone_else_out() {
    let server = Server::new(false).await;
    let victim = server.person().await;
    let mut last = 0;
    for _ in 0..40 {
        last = try_login(&server, &victim.email, "wrong", ATTACKER).await;
    }
    assert_eq!(last, 429);
    assert_eq!(
        try_login(&server, &victim.email, PASSWORD, VICTIM).await,
        200
    );
}

#[tokio::test]
async fn one_address_cannot_try_many_accounts() {
    let server = Server::new(false).await;
    let mut attempts = 0;
    while try_login(&server, &format!("{}@example.com", random()), "x", ATTACKER).await == 400 {
        attempts += 1;
        assert!(attempts <= 50, "no limit");
    }
    assert_eq!(attempts, 50);
    let other = format!("{}@example.com", random());
    assert_eq!(try_login(&server, &other, "x", VICTIM).await, 400);
}

/// Postgres makes a small `i` of a capital one with a dot, Rust does not.
#[tokio::test]
async fn spellings_of_an_address_share_a_limit() {
    let server = Server::new(false).await;
    let same: bool = sqlx::query_scalar("SELECT lower('İ') = 'i'")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert!(
        same,
        "this database has other rules, so the test shows nothing"
    );
    let person = server.person().await;
    let name = random();
    sqlx::query("UPDATE users SET email = $2 WHERE id = $1")
        .bind(person.id)
        .bind(format!("i{name}@example.com"))
        .execute(&server.pool)
        .await
        .unwrap();
    let mut last = 0;
    for _ in 0..40 {
        last = try_login(&server, &format!("i{name}@example.com"), "wrong", ATTACKER).await;
    }
    assert_eq!(last, 429);
    let other = format!("İ{name}@example.com");
    assert_eq!(try_login(&server, &other, PASSWORD, ATTACKER).await, 429);
}

#[tokio::test]
async fn one_login_at_a_time_for_each_account() {
    let server = Server::new(false).await;
    let person = server.person().await;
    for email in [person.email.clone(), format!("{}@example.com", random())] {
        server.clock.sleeps();
        // The first does not end before the others have come.
        server.clock.hold();
        let tries = (0..5).map(|_| try_login(&server, &email, "wrong", VICTIM));
        let mut tries: FuturesUnordered<_> = tries.collect();
        for _ in 0..4 {
            let status = tokio::select! {
                status = tries.next() => status,
                () = server.clock.until_asleep(2) => panic!("two at a time"),
            };
            assert_eq!(status, Some(429));
        }
        server.clock.release();
        assert_eq!(tries.next().await, Some(400));
        // The place is free again.
        assert_eq!(try_login(&server, &email, "wrong", VICTIM).await, 400);
    }
}

#[tokio::test]
async fn made_up_keys_do_not_use_up_the_checks_of_old_ones() {
    let server = Server::new(false).await;
    let person = server.person().await;
    // Rows without a mask allow every key. A test that failed may have left some.
    let _only = server.empty_masks().await;
    sqlx::query("UPDATE personal_api_keys SET mask_value = '!' WHERE mask_value = ''")
        .execute(&server.pool)
        .await
        .unwrap();
    let old = format!("pbkdf2_sha256$260000$posthog_personal_api_key${}", random());
    server.stored_key(person.id, &old, &["*"], None, None).await;
    for _ in 0..60 {
        let key = As::Key(format!("phx_{}", random()));
        server.get(&key, "/api/users/@me/").await.expect(401);
    }
}

#[tokio::test]
async fn slow_checks_of_old_keys_are_limited() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let old = format!("pbkdf2_sha256$260000$posthog_personal_api_key${}", random());
    server.stored_key(person.id, &old, &["*"], None, None).await;
    // The mask of all keys here.
    server.set_mask(person.id, "phx_...abcd").await;
    let tries = (0..30).map(|_| {
        let key = As::Key(format!("phx_{}abcd", random()));
        server.get(&key, "/api/users/@me/")
    });
    // Those over the limit are refused without waiting for the others.
    let replies = futures::future::join_all(tries).await;
    let refused = replies.iter().filter(|reply| reply.status == 429);
    assert_eq!(refused.count(), 20);
    run(
        &server,
        "DELETE FROM personal_api_keys WHERE user_id = $1",
        person.id,
    )
    .await;
}

#[tokio::test]
async fn login_from_another_site_is_refused() {
    let server = Server::new(false).await;
    let person = server.person().await;
    for (origin, status) in [("http://evil.example", 403), (crate::support::ORIGIN, 200)] {
        for path in ["/api/login/", "/api/reset/"] {
            let request = axum::http::Request::post(path)
                .header("origin", origin)
                .header("content-type", "application/json")
                .body(login(&person.email, PASSWORD).to_string().into());
            let reply = server.send(request.unwrap()).await;
            assert_eq!(reply.status, status, "{path} from {origin}");
        }
    }
}

#[tokio::test]
async fn password_confirmation_is_limited() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let path = "/api/users/@me/two_factor_start_setup/";
    let send = |password: &str| {
        let body = json!({ "current_password": password });
        server.post(&person.cookie, path, body)
    };
    for _ in 0..10 {
        send("wrong").await.expect(400);
    }
    send(PASSWORD).await.expect(429);
}

#[tokio::test]
async fn keys_for_environments_see_no_organisation() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (project, teams) = server.project(organization, false, 1).await;
    let limited = server.personal_key(owner.id, &["*"], Some(&teams), None);
    let limited = limited.await;
    let path = format!("/api/organizations/{organization}/");
    for end in ["", "members/", "invites/", "projects/", "activity_log/"] {
        let reply = server.get(&limited, &format!("{path}{end}")).await;
        assert_eq!(reply.status, 404, "{end}");
    }
    let new = json!({ "name": "x" });
    server
        .post(&limited, "/api/projects/", new)
        .await
        .expect(404);
    let list = server.get(&limited, "/api/organizations/").await;
    assert_eq!(list.expect(200).body["count"], 0);
    let me = server
        .get(&limited, "/api/users/@me/")
        .await
        .expect(200)
        .body;
    assert!(me["organization"].is_null());
    assert_eq!(me["organizations"], json!([]));
    assert_eq!(me["team"]["id"], teams[0]);
    let one = format!("/api/projects/{project}/");
    server.get(&limited, &one).await.expect(200);
}

#[tokio::test]
async fn keys_cannot_give_levels_or_get_links() {
    for mail in [true, false] {
        let server = Server::new(mail).await;
        let organization = server.organization().await;
        let owner = server.member(organization, 15).await;
        let member = server.member(organization, 1).await;
        let key = server.personal_key(owner.id, &["*"], None, None).await;
        let path = format!("/api/organizations/{organization}/");
        for (level, send_email, allowed) in [(1, true, false), (1, false, false), (8, true, false)]
        {
            let email = format!("{}@example.com", random());
            let body = json!({ "target_email": email, "level": level, "send_email": send_email });
            let reply = server.post(&key, &format!("{path}invites/"), body).await;
            let expected = if allowed { 201 } else { 403 };
            assert_eq!(
                reply.status, expected,
                "level {level}, send {send_email}, mail {mail}"
            );
        }
        let one = format!("{path}members/{}/", member.uuid);
        for (level, status) in [(15, 403), (8, 403), (1, 200)] {
            let body = json!({ "level": level });
            let reply = server.call(&key, "PATCH", &one, body).await;
            assert_eq!(reply.status, status, "level {level}");
        }
    }
}

#[tokio::test]
async fn limits_of_a_key_are_short_lists() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 8).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let path = "/api/personal_api_keys/";
    let new = |scopes: Vec<&str>, teams: Vec<i64>| {
        let body = json!({ "label": "x", "scopes": scopes, "scoped_teams": teams });
        server.post(&person.cookie, path, body)
    };
    let twice = new(vec!["*", "*"], vec![teams[0]; 2])
        .await
        .expect(201)
        .body;
    assert_eq!(twice["scopes"], json!(["*"]));
    assert_eq!(twice["scoped_teams"], json!([teams[0]]));
    let many = new(vec!["*"; 101], vec![]).await.expect(400);
    assert_eq!(many.body["attr"], "scopes");
    let many = new(vec!["*"], vec![teams[0]; 101]).await.expect(400);
    assert_eq!(many.body["attr"], "scoped_teams");
}

#[tokio::test]
async fn the_number_of_keys_is_limited_also_at_the_same_time() {
    let server = Server::new(false).await;
    let person = server.person().await;
    for _ in 0..49 {
        let stored = sha256_form(&random());
        server
            .stored_key(person.id, &stored, &["*"], None, None)
            .await;
    }
    let body = json!({ "label": "x", "scopes": ["*"] });
    let tries =
        (0..6).map(|_| server.post(&person.cookie, "/api/personal_api_keys/", body.clone()));
    // Keys can be counted but not added, until all requests have got that far.
    let mut db = server.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE personal_api_keys IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *db)
        .await
        .unwrap();
    let release = async {
        server.until_blocked(&mut db).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        db.commit().await.unwrap();
    };
    let (replies, ()) = tokio::join!(futures::future::join_all(tries), release);
    let made = replies.iter().filter(|reply| reply.status == 201).count();
    let refused = replies.iter().filter(|reply| reply.status == 409).count();
    assert_eq!((made, refused), (1, 5));
}

#[tokio::test]
async fn old_activity_is_deleted() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    for age in ["364 days", "366 days"] {
        sqlx::query(
            "INSERT INTO activity_log (organization_id, scope, item_id, action, created_at)
             VALUES ($1, 'Team', '1', 'updated', now() - $2::text::interval)",
        )
        .bind(organization)
        .bind(age)
        .execute(&server.pool)
        .await
        .unwrap();
    }
    let stop = tokio_util::sync::CancellationToken::new();
    let job = &app_api::accounts::jobs()[0];
    job.run(&server.context, json!({}), stop).await.unwrap();
    let left = sqlx::query_scalar("SELECT count(*) FROM activity_log WHERE organization_id = $1");
    let left: i64 = left
        .bind(organization)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(left, 1);
}

#[tokio::test]
async fn what_was_deleted_is_gone_after_30_days() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let (_, teams) = server.project(organization, false, 1).await;
    for (age, name) in [
        (Some("31 days"), "old"),
        (Some("29 days"), "new"),
        (None, "here"),
    ] {
        for insert in [
            "INSERT INTO comments (team_id, scope, item_id, content, deleted_at)
             SELECT id, 'Insight', '1', $2, now() - $3::text::interval FROM teams WHERE id = $1",
            "INSERT INTO surveys (id, team_id, name, deleted_at)
             SELECT gen_random_uuid(), id, $2, now() - $3::text::interval
             FROM teams WHERE id = $1",
            "INSERT INTO annotations (organization_id, project_id, content, date_marker,
                 deleted_at)
             SELECT p.organization_id, p.id, $2, now(), now() - $3::text::interval
             FROM teams t JOIN projects p ON p.id = t.project_id WHERE t.id = $1",
        ] {
            let insert = sqlx::query(insert).bind(teams[0]).bind(name).bind(age);
            insert.execute(&server.pool).await.unwrap();
        }
    }
    // The answer of a thread that is hidden goes with it.
    sqlx::query(
        "INSERT INTO comments (team_id, scope, item_id, content, source_comment)
         SELECT team_id, scope, item_id, 'answer to ' || content, id FROM comments
         WHERE team_id = $1",
    )
    .bind(teams[0])
    .execute(&server.pool)
    .await
    .unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let job = &app_api::accounts::jobs()[0];
    job.run(&server.context, json!({}), stop).await.unwrap();
    for (select, expected) in [
        (
            "SELECT content FROM comments WHERE team_id = $1 ORDER BY content",
            vec!["answer to here", "answer to new", "here", "new"],
        ),
        (
            "SELECT name FROM surveys WHERE team_id = $1 ORDER BY name",
            vec!["here", "new"],
        ),
        (
            "SELECT content FROM annotations a JOIN teams t ON t.project_id = a.project_id
             WHERE t.id = $1 ORDER BY content",
            vec!["here", "new"],
        ),
    ] {
        let left: Vec<String> = sqlx::query_scalar(select)
            .bind(teams[0])
            .fetch_all(&server.pool)
            .await
            .unwrap();
        assert_eq!(left, expected, "{select}");
    }
}

#[tokio::test]
async fn who_manages_the_instance() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let staff = server.member(organization, 1).await;
    let staff_flag = "UPDATE users SET is_instance_admin = true WHERE id = $1";
    run(&server, staff_flag, staff.id).await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let here = [organization];
    let key = |user, scopes: &'static [&'static str]| server.personal_key(user, scopes, None, None);
    let rows = [
        ("staff", staff.cookie.clone(), 200),
        ("owner", owner.cookie.clone(), 403),
        ("nobody", As::Nobody, 401),
        ("full key", key(staff.id, &["*"]).await, 200),
        ("full key of the owner", key(owner.id, &["*"]).await, 403),
        (
            "key with scopes",
            key(staff.id, &["organization:write", "user:write"]).await,
            403,
        ),
        (
            "key for teams",
            server
                .personal_key(staff.id, &["*"], Some(&teams), None)
                .await,
            403,
        ),
        (
            "key for no team",
            server.personal_key(staff.id, &["*"], Some(&[]), None).await,
            403,
        ),
        (
            "key for here",
            server
                .personal_key(staff.id, &["*"], None, Some(&here))
                .await,
            403,
        ),
        ("secret key", server.team_key(teams[0], &["*"]).await, 403),
    ];
    for (name, who, expected) in rows {
        for write in [false, true] {
            let result = server.accounts.instance_admin(&who.headers(), write).await;
            let status = match result {
                Ok(user) => {
                    assert_eq!(user.0, staff.id);
                    200
                }
                Err(error) => {
                    use axum::response::IntoResponse as _;
                    error.into_response().status().as_u16()
                }
            };
            assert_eq!(status, expected, "{name}, write {write}");
        }
    }
    let mut headers = staff.cookie.headers();
    headers.remove("origin");
    assert!(
        server
            .accounts
            .instance_admin(&headers, false)
            .await
            .is_ok()
    );
    assert!(
        server
            .accounts
            .instance_admin(&headers, true)
            .await
            .is_err()
    );
}

/// The translations of PostHog's addresses read the body themselves, before any handler does.
#[tokio::test]
async fn translated_addresses_have_the_same_guard() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let base = format!("/api/projects/{}", teams[0]);
    let path = format!("{base}/feature_flags/bulk_delete/");
    // 3 MB of text, and far more than that once it is read.
    let many = json!({ "ids": vec![0; 1_500_000] });
    let reply = server.post(&person.cookie, &path, many).await.expect(400);
    let detail = reply.body["detail"].as_str().unwrap();
    assert!(detail.contains("too many values"), "{detail}");
    let few = json!({ "ids": [] });
    let reply = server.post(&person.cookie, &path, few).await.expect(400);
    assert_eq!(reply.body["attr"], "ids");
    // Postgres takes no NUL.
    let path = format!("{base}/feature_flags/%00/status/");
    server.get(&person.cookie, &path).await.expect(404);
}
