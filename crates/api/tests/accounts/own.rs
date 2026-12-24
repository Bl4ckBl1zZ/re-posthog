//! Organisations that somebody makes, and the end or another address of an account.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::login::{drop_schema, empty_server, sign_up};
use crate::support::{As, PASSWORD, Person, Server, link_token, login, random};

async fn manage(server: &Server, person: &Person) {
    sqlx::query("UPDATE users SET is_instance_admin = true WHERE id = $1")
        .bind(person.id)
        .execute(&server.pool)
        .await
        .unwrap();
}

async fn restrict(server: &Server, organization: Uuid, domain: &str) {
    sqlx::query("UPDATE organizations SET allowed_domains = ARRAY[$2] WHERE id = $1")
        .bind(organization)
        .bind(domain)
        .execute(&server.pool)
        .await
        .unwrap();
}

fn change(email: &str) -> Value {
    json!({ "email": email, "current_password": PASSWORD })
}

const EMAIL: &str = "/api/users/@me/change_email/";
const ME: &str = "/api/users/@me/";

#[tokio::test]
async fn another_organisation_is_apart_from_the_first() {
    let server = Server::new(false).await;
    let first = server.organization().await;
    let owner = server.member(first, 15).await;
    let colleague = server.member(first, 15).await;
    let (_, teams) = server.project(first, false, 1).await;
    let new = json!({ "name": "Second", "project_name": "Shop" });
    let me = server.get(&owner.cookie, ME).await.expect(200).body;
    assert_eq!(me["can_create_organizations"], false);
    let refused = server.post(&owner.cookie, "/api/organizations/", new.clone());
    let refused = refused.await.expect(403);
    assert!(refused.body["detail"].as_str().unwrap().contains("manage"));
    manage(&server, &owner).await;
    let me = server.get(&owner.cookie, ME).await.expect(200).body;
    assert_eq!(me["can_create_organizations"], true);
    let made = server.post(&owner.cookie, "/api/organizations/", new);
    let made = made.await.expect(201).body;
    assert_eq!(made["membership_level"], 15);
    assert_eq!(made["member_count"], 1);
    assert_eq!(made["projects"][0]["name"], "Shop");
    let (id, team) = (made["id"].as_str().unwrap(), &made["teams"][0]["id"]);
    let me = server.get(&owner.cookie, ME).await.expect(200).body;
    assert_eq!(
        (&me["organization"]["id"], &me["team"]["id"]),
        (&made["id"], team)
    );

    // The other owner of the first one, who also manages the server, gets nothing of it.
    manage(&server, &colleague).await;
    for path in [
        format!("/api/organizations/{id}/"),
        format!("/api/organizations/{id}/members/"),
        format!("/api/organizations/{id}/projects/"),
        format!("/api/projects/{team}/"),
        format!("/api/environments/{team}/"),
        format!("/api/projects/{team}/insights/"),
    ] {
        server.get(&owner.cookie, &path).await.expect(200);
        server.get(&colleague.cookie, &path).await.expect(404);
    }
    let all = server.get(&colleague.cookie, "/api/organizations/").await;
    assert_eq!(all.expect(200).body["count"], 1);
    // And a key for the one does not open the other.
    let key = server
        .personal_key(owner.id, &["*"], None, Some(&[first]))
        .await;
    let own = format!("/api/environments/{}/", teams[0]);
    server.get(&key, &own).await.expect(200);
    let other = format!("/api/environments/{team}/");
    server.get(&key, &other).await.expect(404);
}

#[tokio::test]
async fn another_address_without_mail() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 1).await;
    let other = server.person().await;
    let elsewhere = server.session(person.id).await;
    let email = format!("{}@example.org", random());
    let taken = change(&other.email.to_uppercase());
    let taken = server.post(&person.cookie, EMAIL, taken).await.expect(400);
    assert_eq!(taken.code(), "email_taken");

    // It must not open an organisation that only lets in some domains, or lock anyone out.
    let closed = server.organization().await;
    server.join(closed, &person, 1).await;
    for domain in ["example.org", "example.com"] {
        restrict(&server, closed, domain).await;
        let refused = server.post(&person.cookie, EMAIL, change(&email));
        assert_eq!(refused.await.expect(400).body["attr"], "email", "{domain}");
    }
    restrict(&server, closed, "example.net").await;
    let done = server.post(&person.cookie, EMAIL, change(&email)).await;
    assert_eq!(done.expect(200).body["is_pending"], false);
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(me["email"], json!(email));
    assert_eq!(me["is_email_verified"], false);
    server.get(&elsewhere, ME).await.expect(401);
    let old = login(&person.email, PASSWORD);
    server
        .call_from("203.0.113.9", "/api/login/", old)
        .await
        .expect(400);
    let new = login(&email, PASSWORD);
    server
        .call_from("203.0.113.9", "/api/login/", new)
        .await
        .expect(200);
}

#[tokio::test]
async fn another_address_counts_once_its_link_is_opened() {
    let server = Server::new(true).await;
    let person = server.member(server.organization().await, 1).await;
    let elsewhere = server.session(person.id).await;
    let reset = json!({ "email": person.email });
    server
        .call_from("203.0.113.8", "/api/reset/", reset)
        .await
        .expect(200);
    let reset = link_token(&server.mail_to(&person.email).await.text);
    let verify = "/api/users/@me/verify_email/";
    let email = format!("{}@example.org", random());
    let mut links = Vec::new();
    for _ in 0..2 {
        let asked = server.post(&person.cookie, EMAIL, change(&email)).await;
        assert_eq!(asked.expect(200).body["is_pending"], true);
        links.push(link_token(
            &server.next_mail_to(&email, links.len()).await.text,
        ));
    }
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(
        (&me["email"], &me["pending_email"]),
        (&json!(person.email), &json!(email))
    );
    let token = |n: usize| json!({ "token": links[n] });
    // Only the last one, and only for the person who asked.
    server
        .post(&person.cookie, verify, token(0))
        .await
        .expect(400);
    let stranger = server.person().await;
    server
        .post(&stranger.cookie, verify, token(1))
        .await
        .expect(400);
    server
        .post(&person.cookie, verify, token(1))
        .await
        .expect(200);
    server
        .post(&person.cookie, verify, token(1))
        .await
        .expect(400);
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(
        (&me["email"], &me["is_email_verified"]),
        (&json!(email), &json!(true))
    );
    assert_eq!(me["pending_email"], Value::Null);
    server.get(&elsewhere, ME).await.expect(401);
    // The old address is told, and its link for a new password is dead.
    let told = server.next_mail_to(&person.email, 1).await;
    assert!(told.subject.contains("was changed") && !told.text.contains(&email));
    let check = json!({ "token": reset });
    server
        .call_from("203.0.113.8", "/api/reset/check/", check)
        .await
        .expect(400);
}

#[tokio::test]
async fn another_address_is_given_up_before_its_link_is_opened() {
    let server = Server::new(true).await;
    let person = server.member(server.organization().await, 1).await;
    let email = format!("{}@example.org", random());
    let asked = server.post(&person.cookie, EMAIL, change(&email)).await;
    asked.expect(200);
    let token = link_token(&server.mail_to(&email).await.text);
    let cancel = format!("{EMAIL}cancel/");
    server
        .post(&person.cookie, &cancel, Value::Null)
        .await
        .expect(200);
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(me["pending_email"], Value::Null);
    let verify = "/api/users/@me/verify_email/";
    let late = json!({ "token": token });
    server.post(&person.cookie, verify, late).await.expect(400);
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(me["email"], json!(person.email));
}

#[tokio::test]
async fn an_address_that_somebody_has() {
    let server = Server::new(true).await;
    let person = server.member(server.organization().await, 1).await;
    let other = server.person().await;
    // Only the mail says that there is an account.
    let asked = server
        .post(&person.cookie, EMAIL, change(&other.email))
        .await;
    assert_eq!(asked.expect(200).body["is_pending"], true);
    let mail = server.mail_to(&other.email).await;
    assert!(mail.text.contains("has an account") && !mail.text.contains("http"));
    // It is taken only after the link was sent.
    let email = format!("{}@example.org", random());
    server
        .post(&person.cookie, EMAIL, change(&email))
        .await
        .expect(200);
    let token = link_token(&server.mail_to(&email).await.text);
    sqlx::query("UPDATE users SET email = $2 WHERE id = $1")
        .bind(other.id)
        .bind(&email)
        .execute(&server.pool)
        .await
        .unwrap();
    let verify = json!({ "token": token });
    let verify = server.post(&person.cookie, "/api/users/@me/verify_email/", verify);
    assert_eq!(verify.await.expect(400).code(), "email_taken");
    // A new password also ends a change that a thief may have begun.
    let me = server.get(&person.cookie, ME).await.expect(200).body;
    assert_eq!(me["pending_email"], json!(email));
    let password = json!({ "password": "another good password 5", "current_password": PASSWORD });
    let me = server.call(&person.cookie, "PATCH", ME, password).await;
    assert_eq!(me.expect(200).body["pending_email"], Value::Null);
}

#[tokio::test]
async fn an_account_is_deleted() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 15).await;
    let key = server.personal_key(person.id, &["*"], None, None).await;
    let elsewhere = server.session(person.id).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let insights = format!("/api/projects/{}/insights/", teams[0]);
    let made = server.post(
        &person.cookie,
        &insights,
        json!({ "name": "Mine", "query": {
        "kind": "InsightVizNode", "source": { "kind": "TrendsQuery", "series": [] } } }),
    );
    let made = made.await.expect(201).body;
    let password = || json!({ "current_password": PASSWORD });
    let delete = |who, body| server.call(who, "DELETE", ME, body);

    let wrong = json!({ "current_password": "wrong" });
    delete(&person.cookie, wrong).await.expect(400);
    delete(&key, password()).await.expect(403);
    let alone = delete(&person.cookie, password()).await.expect(409);
    assert!(alone.body["detail"].as_str().unwrap().contains("Acme"));
    let next = server.member(organization, 15).await;
    delete(&person.cookie, password()).await.expect(204);
    for who in [&person.cookie, &elsewhere, &key] {
        server.get(who, ME).await.expect(401);
    }
    let left: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM users WHERE id = $1)
             + (SELECT count(*) FROM organization_members WHERE user_id = $1)",
    )
    .bind(person.id)
    .fetch_one(&server.pool)
    .await
    .unwrap();
    assert_eq!(left, 0);
    // What they made stays.
    let path = format!("{insights}{}/", made["id"]);
    let insight = server.get(&next.cookie, &path).await.expect(200).body;
    assert_eq!(
        (&insight["name"], &insight["created_by"]),
        (&json!("Mine"), &Value::Null)
    );
    let log = format!("/api/organizations/{organization}/activity_log/");
    server.get(&next.cookie, &log).await.expect(200);
    delete(&next.cookie, password()).await.expect(409);
}

/// Rows without a foreign key to the user. What others have stays. An address that was never
/// confirmed can be that of somebody else, who keeps what other organisations have of it.
#[tokio::test]
async fn nothing_names_a_deleted_account() {
    let server = Server::new(false).await;
    for is_verified in [true, false] {
        let (own, foreign) = (server.organization().await, server.organization().await);
        let person = server.member(own, 1).await;
        let other = server.member(own, 15).await;
        let (_, teams) = server.project(own, false, 1).await;
        let (_, others) = server.project(foreign, false, 1).await;
        sqlx::query(
            "UPDATE users SET email_verified_at = CASE WHEN $2 THEN now() END WHERE id = $1",
        )
        .bind(person.id)
        .bind(is_verified)
        .execute(&server.pool)
        .await
        .unwrap();
        // With the letters that a person types.
        let shown = person.email.to_uppercase();
        for (organization, team) in [(own, teams[0]), (foreign, others[0])] {
            for target in [
                shown.clone(),
                format!("x{0}, {shown};{1}", person.email, other.email),
            ] {
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                    "WITH insight AS (
                         INSERT INTO insights (team_id, short_id, query)
                         VALUES ({team}, gen_random_uuid()::text, '{{}}') RETURNING id),
                     subscription AS (
                         INSERT INTO subscriptions (team_id, insight_id, target_type, target_value,
                             frequency, start_date)
                         SELECT {team}, id, 'email', '{target}', 'daily', now() FROM insight
                         RETURNING id),
                     delivery AS (
                         INSERT INTO subscription_deliveries (subscription_id, idempotency_key,
                             trigger_type, target_type, target_value)
                         SELECT id, 'k', 'manual', 'email', '{target}' FROM subscription RETURNING id)
                     INSERT INTO outgoing_messages (team_id, delivery_id, channel, recipient, subject,
                         body, state, error)
                     SELECT {team}, id, 'email', recipient, 's', '{{\"a\": 1}}', state, error
                     FROM delivery, (VALUES ('{shown}', 'waiting', NULL),
                         ('{shown}', 'failed', 'no mailbox {shown}'),
                         ('{1}', 'waiting', NULL)) AS m (recipient, state, error);
                     INSERT INTO organization_invites (organization_id, email, level, token_hash,
                         expires_at)
                     SELECT '{organization}', email, 1, sha256(gen_random_uuid()::text::bytea), now()
                     FROM (VALUES ('{0}'), ('x{0}')) AS i (email);",
                    person.email, other.email
                )))
                .execute(&server.pool)
                .await
                .unwrap();
            }
        }
        server.personal_key(person.id, &["*"], None, None).await;
        // The first of each is of the person.
        let replaced = "INSERT INTO migration_replaced (entity, key, name, column_name, value)
             SELECT 'users', jsonb_build_object('id', id)::text, '', 'email', to_jsonb(email)
                 FROM users WHERE id IN ($1, $2)
             UNION ALL SELECT 'project_members',
                 jsonb_build_object('project_id', 1, 'user_id', id)::text, '', 'level', '1'
                 FROM users WHERE id IN ($1, $2)
             UNION ALL SELECT 'organization_members', jsonb_build_object('id', id)::text, '',
                 'level', '1' FROM organization_members WHERE user_id IN ($1, $2)
             UNION ALL SELECT 'personal_api_keys', jsonb_build_object('id', id)::text, 'Key',
                 'label', '\"Key\"' FROM personal_api_keys WHERE user_id = $1
             UNION ALL SELECT 'subscriptions', '{\"id\": 1}', '', 'target_value', to_jsonb($3::text)
             UNION ALL SELECT 'insights', jsonb_build_object('id', $1)::text, 'i', 'name', '\"i\"'";
        sqlx::query(replaced)
            .bind(person.id)
            .bind(other.id)
            .bind(format!("a@b.test,{shown}"))
            .execute(&server.pool)
            .await
            .unwrap();

        let password = json!({ "current_password": PASSWORD });
        let gone = server.call(&person.cookie, "DELETE", ME, password).await;
        gone.expect(204);

        // Whole addresses only: the one with an x before it is of somebody else.
        let rest = format!("x{},{}", person.email, other.email);
        let count = async |sql: &'static str, organization: Uuid| -> i64 {
            sqlx::query_scalar(sql)
                .bind(organization)
                .bind(&shown)
                .bind(&rest)
                .fetch_one(&server.pool)
                .await
                .unwrap()
        };
        let changed = [
            // Subscriptions that are over, and those that go on without the person.
            "SELECT count(*) FROM subscriptions s JOIN live_teams t ON t.id = s.team_id
             WHERE t.organization_id = $1 AND $2::text <> ''
                 AND ((s.deleted AND s.target_value = '')
                     OR (NOT s.deleted AND s.target_value = $3::text))",
            "SELECT count(*) FROM subscription_deliveries d
             JOIN subscriptions s ON s.id = d.subscription_id JOIN live_teams t ON t.id = s.team_id
             WHERE t.organization_id = $1 AND $2::text <> '' AND d.target_value IN ('', $3::text)",
            "SELECT count(*) FROM outgoing_messages m JOIN live_teams t ON t.id = m.team_id
             WHERE t.organization_id = $1 AND $2::text <> $3::text AND m.recipient = ''
                 AND m.state = 'skipped' AND m.body = '{}'",
            "SELECT count(*) FROM outgoing_messages m JOIN live_teams t ON t.id = m.team_id
             WHERE t.organization_id = $1 AND $2::text <> $3::text AND m.recipient = ''
                 AND m.state = 'failed' AND m.error = 'This account was deleted.'",
            "SELECT 2 - count(*) FROM organization_invites
             WHERE organization_id = $1 AND lower(email) = lower($2) AND $3::text <> ''",
        ];
        for sql in changed {
            assert_eq!(count(sql, own).await, 2, "{sql}");
            let elsewhere = if is_verified { 2 } else { 0 };
            assert_eq!(count(sql, foreign).await, elsewhere, "{sql}");
        }
        for organization in [own, foreign] {
            let others = "SELECT count(*) FROM outgoing_messages m
                 JOIN live_teams t ON t.id = m.team_id
                 WHERE t.organization_id = $1 AND $2::text <> $3::text AND m.recipient <> ''
                     AND lower(m.recipient) <> lower($2) AND m.state = 'waiting'";
            assert_eq!(count(others, organization).await, 2);
            let invites = "SELECT count(*) FROM organization_invites WHERE organization_id = $1
                 AND lower(email) = lower('x' || $2::text) AND $3::text <> ''";
            assert_eq!(count(invites, organization).await, 2);
        }
        let left: Vec<String> = sqlx::query_scalar(
            "SELECT entity FROM migration_replaced
             WHERE key::jsonb->>'id' IN ($1::bigint::text, $2::bigint::text)
                 OR key::jsonb->>'user_id' IN ($1::bigint::text, $2::bigint::text)
                 OR strpos(lower(value::text), lower($3)) > 0
                 OR (entity = 'organization_members' AND key::jsonb->>'id' IN
                     (SELECT id::text FROM organization_members WHERE user_id = $2))
             ORDER BY entity",
        )
        .bind(person.id)
        .bind(other.id)
        .bind(&shown)
        .fetch_all(&server.pool)
        .await
        .unwrap();
        assert_eq!(
            left,
            [
                "insights",
                "organization_members",
                "project_members",
                "users"
            ]
        );
        // The log keeps who left as a number.
        let log = format!("/api/organizations/{own}/activity_log/");
        let log = server.get(&other.cookie, &log).await.expect(200).body;
        let entries = log["results"].as_array().unwrap();
        let entry = entries.iter().find(|entry| entry["activity"] == "left");
        assert_eq!(entry.unwrap()["item_id"], person.id.to_string());
        assert_eq!(entry.unwrap()["user"], Value::Null);
        assert!(
            !log.to_string()
                .to_lowercase()
                .contains(&person.email.to_lowercase())
        );
    }
}

#[tokio::test]
async fn both_owners_delete_their_accounts_at_the_same_time() {
    let server = Server::new(false).await;
    for _ in 0..5 {
        let organization = server.organization().await;
        let (a, b) = (
            server.member(organization, 15).await,
            server.member(organization, 15).await,
        );
        let password = || json!({ "current_password": PASSWORD });
        let (a, b) = tokio::join!(
            server.call(&a.cookie, "DELETE", ME, password()),
            server.call(&b.cookie, "DELETE", ME, password()),
        );
        let mut both = [a.status.as_u16(), b.status.as_u16()];
        both.sort_unstable();
        assert_eq!(both, [204, 409], "{} {}", a.body, b.body);
    }
}

#[tokio::test]
async fn somebody_always_manages_the_server() {
    let (server, schema) = empty_server(false, false).await;
    let ada = server.post(&As::Nobody, "/api/signup/", sign_up("ada@example.com"));
    let ada = As::Cookie(ada.await.expect(201).cookie().unwrap());
    let organization: Uuid = sqlx::query_scalar("SELECT id FROM organizations")
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let other = server.member(organization, 15).await;
    let password = || json!({ "current_password": PASSWORD });
    let refused = server
        .call(&ada, "DELETE", ME, password())
        .await
        .expect(409);
    assert!(
        refused.body["detail"]
            .as_str()
            .unwrap()
            .contains("make-admin")
    );
    let make = |email: String| {
        let pool = server.pool.clone();
        async move { app_api::accounts::make_instance_admin(&pool, &email).await }
    };
    assert!(make("nobody@example.com".into()).await.is_err());
    make(other.email.to_uppercase()).await.unwrap();
    sqlx::query("UPDATE migration_state SET open_since = now()")
        .execute(&server.pool)
        .await
        .unwrap();
    server
        .call(&ada, "DELETE", ME, password())
        .await
        .expect(204);
    // A copy must not bring the address back.
    let gone = app_core::migration::erased_accounts(&server.pool).await;
    assert_eq!(gone.unwrap().len(), 1);
    drop_schema(server, schema).await;
}
