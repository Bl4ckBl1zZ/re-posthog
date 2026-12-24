//! Every endpoint with good input, bad input, no credentials, and as a stranger.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{As, PASSWORD, Person, Server};

struct World {
    owner: Person,
    stranger: Person,
    /// Another organisation of the owner.
    other: Uuid,
    ids: Vec<(&'static str, String)>,
}

/// An organisation with one of everything, and the owner of another one.
async fn world(server: &Server) -> World {
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let user = server.member(organization, 1).await;
    let (project, teams) = server.project(organization, true, 2).await;
    server
        .project_member(organization, project, user.id, false)
        .await;
    let stranger = server.member(server.organization().await, 15).await;
    sqlx::query("UPDATE users SET is_instance_admin = true WHERE id = $1")
        .bind(owner.id)
        .execute(&server.pool)
        .await
        .unwrap();
    server.team_key(teams[1], &["feature_flag:read"]).await;
    server.personal_key(owner.id, &["*"], None, None).await;
    server.session(owner.id).await;
    sqlx::query(
        "INSERT INTO pictures (user_id, organization_id, project_id, content_type, data)
         VALUES ($1, NULL, NULL, 'image/png', 'x'), (NULL, $2, NULL, 'image/png', 'x'),
             (NULL, NULL, $3, 'image/png', 'x')",
    )
    .bind(owner.id)
    .bind(organization)
    .bind(project)
    .execute(&server.pool)
    .await
    .unwrap();
    let invites = format!("/api/organizations/{organization}/invites/");
    let invite = json!({ "target_email": format!("{}@example.com", Uuid::new_v4()) });
    let invite = server
        .post(&owner.cookie, &invites, invite)
        .await
        .expect(201);
    let secret: Uuid = sqlx::query_scalar("SELECT id FROM team_secret_keys WHERE team_id = $1")
        .bind(teams[1])
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let key: String = sqlx::query_scalar("SELECT id FROM personal_api_keys WHERE user_id = $1")
        .bind(owner.id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    let session: String = sqlx::query_scalar(
        "SELECT encode(token_hash, 'hex') FROM sessions WHERE user_id = $1
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(owner.id)
    .fetch_one(&server.pool)
    .await
    .unwrap();
    let id = invite.body["id"].as_str().unwrap().to_owned();
    let other = server.organization().await;
    server.join(other, &owner, 15).await;
    World {
        // The second environment, because the first cannot be deleted alone.
        ids: vec![
            ("{organization}", organization.to_string()),
            ("{project}", project.to_string()),
            ("{environment}", teams[1].to_string()),
            ("{user}", user.uuid.to_string()),
            ("{invite}", id),
            ("{key}", secret.to_string()),
            ("{id}", key),
            ("{session}", session),
        ],
        other,
        owner,
        stranger,
    }
}

impl World {
    fn body(&self, case: &Case) -> Value {
        let text = case.good.to_string();
        let text = text.replace("{other}", &self.other.to_string());
        serde_json::from_str(&text).unwrap()
    }

    fn fill(&self, path: &str) -> String {
        // For the user's own account the id in the path is the owner's.
        let own = path.strip_prefix("/api/users/{user}");
        let path = own.map_or(path.to_owned(), |rest| {
            format!("/api/users/{}{rest}", self.owner.uuid)
        });
        let ids = self.ids.iter();
        ids.fold(path, |path, (name, value)| path.replace(name, value))
    }
}

struct Case {
    method: &'static str,
    path: &'static str,
    good: Value,
    status: u16,
    /// Bodies that get 400.
    bad: Vec<Value>,
}

fn case(method: &'static str, path: &'static str, good: Value, status: u16) -> Case {
    let bad = vec![];
    Case {
        method,
        path,
        good,
        status,
        bad,
    }
}

impl Case {
    fn bad(mut self, bad: impl IntoIterator<Item = Value>) -> Self {
        self.bad.extend(bad);
        self
    }
}

fn cases() -> Vec<Case> {
    let password = || json!({ "current_password": PASSWORD });
    let wrong_password = || [json!({}), json!({ "current_password": "wrong" })];
    let named = || json!({ "name": "New" });
    let no_name = || [json!({}), json!({ "name": " " }), json!({ "name": 1 })];
    let bad_name = || [json!({ "name": "" }), json!({ "name": "x".repeat(300) })];
    let empty = || Value::Null;
    let picture = || json!({ "data": "iVBORw0KGgo=" });
    let no_picture = || {
        [
            json!({}),
            json!({ "data": "§" }),
            json!({ "data": "PHN2Zz4=" }),
        ]
    };
    vec![
        case("GET", "/api/users/{user}/picture/", empty(), 200),
        case("PUT", "/api/users/{user}/picture/", picture(), 200).bad(no_picture()),
        case("DELETE", "/api/users/{user}/picture/", empty(), 204),
        case(
            "GET",
            "/api/organizations/{organization}/picture/",
            empty(),
            200,
        ),
        case(
            "PUT",
            "/api/organizations/{organization}/picture/",
            picture(),
            200,
        )
        .bad(no_picture()),
        case(
            "DELETE",
            "/api/organizations/{organization}/picture/",
            empty(),
            204,
        ),
        case("GET", "/api/projects/{project}/picture/", empty(), 200),
        case("PUT", "/api/projects/{project}/picture/", picture(), 200).bad(no_picture()),
        case("DELETE", "/api/projects/{project}/picture/", empty(), 204),
        case(
            "GET",
            "/api/organizations/{organization}/project_members/",
            empty(),
            200,
        ),
        case(
            "GET",
            "/api/organizations/{organization}/members/{user}/belongings/",
            empty(),
            200,
        ),
        case(
            "POST",
            "/api/organizations/{organization}/invites/bulk/",
            json!({ "invites": [
                { "target_email": "one@example.com", "level": 15, "name": "One" },
                { "target_email": "two@example.com" },
            ], "message": "Hi" }),
            201,
        )
        .bad([
            json!({ "invites": [] }),
            json!({ "invites": [{ "target_email": "x" }] }),
            json!({ "invites": [{ "target_email": "a@b.example" },
                { "target_email": "A@b.example" }] }),
            json!({ "invites": [{ "target_email": "a@b.example", "projects": [{ "id": -1 }] }] }),
            json!({ "invites": [{ "target_email": "a@b.example" }], "message": "x".repeat(2000) }),
        ]),
        case(
            "GET",
            "/api/organizations/{organization}/activity_log/export/",
            empty(),
            200,
        ),
        case(
            "GET",
            "/api/projects/{project}/activity_log/export/",
            empty(),
            200,
        ),
        case(
            "POST",
            "/api/projects/{project}/move/",
            json!({ "organization_id": "{other}" }),
            200,
        )
        .bad([
            json!({}),
            json!({ "organization_id": Uuid::nil() }),
            json!({ "organization_id": "x" }),
        ]),
        case(
            "POST",
            "/api/environments/{environment}/apply_test_account_filter/",
            json!({ "enabled": true }),
            200,
        )
        .bad([json!({}), json!({ "enabled": "x" })]),
        case(
            "PATCH",
            "/api/environments/{environment}/project_secret_api_keys/{key}/",
            json!({ "label": "renamed" }),
            200,
        )
        .bad([
            json!({ "label": "" }),
            json!({ "scopes": [] }),
            json!({ "scopes": ["*"] }),
        ]),
        case(
            "POST",
            "/api/environments/{environment}/project_secret_api_keys/{key}/roll/",
            empty(),
            200,
        ),
        case("GET", "/api/users/{user}/", empty(), 200),
        case("PATCH", "/api/users/{user}/", named(), 200)
            .bad(bad_name())
            .bad([
                json!({ "password": "new password" }),
                json!({ "password": "short", "current_password": PASSWORD }),
                json!({ "password": "password", "current_password": PASSWORD }),
                json!({ "set_current_organization": Uuid::new_v4() }),
                json!({ "set_current_team": -1 }),
                json!({ "settings": { "x": "x".repeat(70_000) } }),
            ]),
        case("GET", "/api/users/{user}/two_factor_status/", empty(), 200),
        case(
            "POST",
            "/api/users/{user}/two_factor_start_setup/",
            password(),
            200,
        )
        .bad(wrong_password()),
        case(
            "POST",
            "/api/users/{user}/change_email/",
            json!({ "email": format!("{}@example.com", Uuid::new_v4()),
                "current_password": PASSWORD }),
            200,
        )
        .bad([
            json!({ "email": "x@example.com" }),
            json!({ "email": "x", "current_password": PASSWORD }),
            json!({ "email": "x@example.com", "current_password": "wrong" }),
        ]),
        case(
            "POST",
            "/api/users/{user}/change_email/cancel/",
            empty(),
            200,
        ),
        case("GET", "/api/users/{user}/login_sessions/", empty(), 200),
        case(
            "DELETE",
            "/api/users/{user}/login_sessions/{session}/",
            empty(),
            204,
        ),
        case(
            "POST",
            "/api/users/{user}/login_sessions/revoke_others/",
            empty(),
            200,
        ),
        case("GET", "/api/organizations/", empty(), 200),
        case("POST", "/api/organizations/", named(), 201)
            .bad(no_name())
            .bad([json!({ "name": "New", "project_name": " " })]),
        case("GET", "/api/organizations/{organization}/", empty(), 200),
        case("PATCH", "/api/organizations/{organization}/", named(), 200)
            .bad(bad_name())
            .bad([
                json!({ "enforce_2fa": true }),
                json!({ "enforce_2fa": "x" }),
                json!({ "member_notice": { "message": " " } }),
                json!({ "member_notice": { "message": "x",
                    "action": { "label": "Go", "url": "javascript:alert(1)" } } }),
            ]),
        case("DELETE", "/api/organizations/{organization}/", empty(), 204),
        case(
            "GET",
            "/api/organizations/{organization}/members/",
            empty(),
            200,
        ),
        case(
            "PATCH",
            "/api/organizations/{organization}/members/{user}/",
            json!({ "level": 8 }),
            200,
        )
        .bad([json!({}), json!({ "level": 9 }), json!({ "level": "x" })]),
        case(
            "DELETE",
            "/api/organizations/{organization}/members/{user}/",
            empty(),
            204,
        ),
        case(
            "POST",
            "/api/organizations/{organization}/members/{user}/password_reset/",
            empty(),
            200,
        ),
        case(
            "GET",
            "/api/organizations/{organization}/invites/",
            empty(),
            200,
        ),
        case(
            "POST",
            "/api/organizations/{organization}/invites/",
            json!({ "target_email": "new@example.com", "level": 15 }),
            201,
        )
        .bad([
            json!({}),
            json!({ "target_email": "x" }),
            json!({ "target_email": "a@example.com", "level": 2 }),
        ]),
        case(
            "DELETE",
            "/api/organizations/{organization}/invites/{invite}/",
            empty(),
            204,
        ),
        case(
            "GET",
            "/api/organizations/{organization}/projects/",
            empty(),
            200,
        ),
        case(
            "POST",
            "/api/organizations/{organization}/projects/",
            named(),
            201,
        )
        .bad(no_name()),
        case(
            "GET",
            "/api/organizations/{organization}/activity_log/",
            empty(),
            200,
        ),
        case("GET", "/api/projects/", empty(), 200),
        case("POST", "/api/projects/", named(), 201).bad(no_name()),
        case("GET", "/api/projects/{project}/", empty(), 200),
        case("PATCH", "/api/projects/{project}/", named(), 200)
            .bad(bad_name())
            .bad([
                json!({ "is_private": 1 }),
                json!({ "tags": [" "] }),
                json!({ "tags": ["x".repeat(61)] }),
                // Also if they are all the same.
                json!({ "tags": vec!["x"; 101] }),
            ]),
        case("DELETE", "/api/projects/{project}/", empty(), 204),
        case("GET", "/api/projects/{project}/members/", empty(), 200),
        case(
            "PUT",
            "/api/projects/{project}/members/{user}/",
            json!({ "is_admin": true }),
            204,
        )
        .bad([json!({ "is_admin": "x" }), json!("x")]),
        case(
            "DELETE",
            "/api/projects/{project}/members/{user}/",
            empty(),
            204,
        ),
        case("GET", "/api/projects/{project}/environments/", empty(), 200),
        case(
            "POST",
            "/api/projects/{project}/environments/",
            named(),
            201,
        )
        .bad(no_name()),
        case("GET", "/api/projects/{project}/activity_log/", empty(), 200),
        case("GET", "/api/environments/{environment}/", empty(), 200),
        case("PATCH", "/api/environments/{environment}/", named(), 200)
            .bad(bad_name())
            .bad([
                json!({ "timezone": "Mars/Base" }),
                json!({ "week_start_day": 2 }),
                json!({ "drop_events_older_than_seconds": 0 }),
                json!({ "event_retention_days": 0 }),
                json!({ "event_retention_days": 40_000 }),
                json!({ "replay_retention_days": 0 }),
                json!({ "test_account_filters": {} }),
                json!({ "app_urls": ["a\nb"] }),
                json!({ "app_urls": ["shop.example.com"] }),
                json!({ "settings": { "api_token": "phc_mine" } }),
                json!({ "settings": { "x": "\0" } }),
                json!({ "app_urls": ["example.com"] }),
                json!({ "test_account_filters": ["x"] }),
                json!({ "path_cleaning_filters": [{ "alias": "x" }] }),
                json!({ "path_cleaning_filters": [{ "regex": "(" }] }),
                json!({ "settings": { "autocapture_opt_out": "yes" } }),
                json!({ "settings": { "session_recording_sample_rate": "1.5" } }),
                json!({ "settings": { "recording_domains": [1] } }),
                json!({ "settings": { "base_currency": "euro" } }),
                json!({ "settings": { "default_experiment_confidence_level": 1 } }),
                json!({ "settings": { "default_experiment_stats_method": "guess" } }),
                json!({ "settings": { "modifiers": { "customChannelTypeRules":
                    [{ "channel_type": "", "combiner": "AND", "items": [] }] } } }),
                json!({ "settings": { "session_recording_url_trigger_config": ["/a"] } }),
                json!({ "settings": { "session_recording_url_blocklist_config":
                    [{ "url": "/a", "matching": "exact" }] } }),
                json!({ "settings": { "session_recording_event_trigger_config": [{}] } }),
                json!({ "settings": { "session_recording_trigger_match_type_config": "or" } }),
                json!({ "settings": { "session_recording_linked_flag": { "id": 1, "key": "" } } }),
                json!({ "settings": { "session_recording_trigger_groups": { "version": 2 } } }),
            ]),
        case("DELETE", "/api/environments/{environment}/", empty(), 204),
        case(
            "PATCH",
            "/api/environments/{environment}/reset_token/",
            empty(),
            200,
        ),
        case(
            "GET",
            "/api/environments/{environment}/project_secret_api_keys/",
            empty(),
            200,
        ),
        case(
            "POST",
            "/api/environments/{environment}/project_secret_api_keys/",
            json!({ "label": "server" }),
            201,
        )
        .bad([
            json!({}),
            json!({ "label": "x", "scopes": [] }),
            json!({ "label": "x", "scopes": ["*"] }),
        ]),
        case(
            "DELETE",
            "/api/environments/{environment}/project_secret_api_keys/{key}/",
            empty(),
            204,
        ),
        case("GET", "/api/personal_api_keys/", empty(), 200),
        case(
            "POST",
            "/api/personal_api_keys/",
            json!({ "label": "x", "scopes": ["insight:read"] }),
            201,
        )
        .bad([
            json!({ "scopes": ["*"] }),
            json!({ "label": "x", "scopes": [] }),
            json!({ "label": "x", "scopes": ["nothing:read"] }),
            json!({ "label": "x", "scopes": ["insight:admin"] }),
            json!({ "label": "x", "scopes": ["*"], "expires_at": "2020-01-01T00:00:00Z" }),
            json!({ "label": "x", "scopes": ["*"], "scoped_teams": [-1] }),
            json!({ "label": "x", "scopes": ["*"], "scoped_organizations": [Uuid::new_v4()] }),
        ]),
        case("GET", "/api/personal_api_keys/{id}/", empty(), 200),
        case(
            "PATCH",
            "/api/personal_api_keys/{id}/",
            json!({ "label": "y" }),
            200,
        )
        .bad([
            json!({ "label": "" }),
            json!({ "scopes": ["x"] }),
            json!({ "expires_at": "2020-01-01T00:00:00Z" }),
        ]),
        case("DELETE", "/api/personal_api_keys/{id}/", empty(), 204),
        case("POST", "/api/personal_api_keys/{id}/roll/", empty(), 200),
    ]
}

/// Tested in `login` and others, because they work without credentials or need more steps.
const ELSEWHERE: [(&str, &str); 20] = [
    ("GET", "/_preflight/"),
    ("POST", "/api/signup/"),
    ("GET", "/api/signup/{token}/"),
    ("POST", "/api/signup/{token}/"),
    ("POST", "/api/login/"),
    ("POST", "/api/login/token/"),
    ("POST", "/api/logout/"),
    ("POST", "/api/reset/"),
    ("POST", "/api/reset/check/"),
    ("POST", "/api/reset/complete/"),
    ("DELETE", "/api/users/{user}/"),
    // In `invites`.
    ("GET", "/api/users/{user}/invites/"),
    ("POST", "/api/users/{user}/invites/{invite}/"),
    ("DELETE", "/api/users/{user}/invites/{invite}/"),
    // Needs a server with mail. In `extras`.
    (
        "POST",
        "/api/organizations/{organization}/invites/{invite}/resend/",
    ),
    ("POST", "/api/users/{user}/request_email_verification/"),
    ("POST", "/api/users/{user}/verify_email/"),
    ("POST", "/api/users/{user}/two_factor_validate/"),
    ("POST", "/api/users/{user}/two_factor_backup_codes/"),
    ("POST", "/api/users/{user}/two_factor_disable/"),
];

#[test]
fn no_endpoint_is_forgotten() {
    let doc = serde_json::to_value(app_api::openapi()).unwrap();
    let ours = [
        "login",
        "users",
        "organizations",
        "projects",
        "environments",
        "api keys",
    ];
    let mut described = BTreeSet::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            let tag = operation["tags"][0].as_str().unwrap_or_default();
            if ours.contains(&tag) {
                described.insert((method.to_uppercase(), path.clone()));
            }
        }
    }
    let tested = cases().into_iter().map(|case| (case.method, case.path));
    let tested = tested.chain(ELSEWHERE);
    let tested: BTreeSet<_> = tested
        .map(|(method, path)| (method.to_owned(), path.to_owned()))
        .collect();
    assert_eq!(described, tested);
}

#[tokio::test]
async fn every_endpoint() {
    let server = Server::new(false).await;
    for case in cases() {
        let world = world(&server).await;
        let path = world.fill(case.path);
        let name = format!("{} {}", case.method, case.path);
        let good = world.body(&case);
        let call = async |who: &As, path: &str, body: &Value| {
            server.call(who, case.method, path, body.clone()).await
        };

        let nobody = call(&As::Nobody, &path, &good).await;
        assert_eq!(nobody.status, 401, "{name} without credentials");
        assert_eq!(nobody.body["type"], "authentication_error");

        let names_an_object = case.path.contains('{');
        if names_an_object {
            let stranger = call(&world.stranger.cookie, &path, &good).await;
            assert_eq!(
                stranger.status, 404,
                "{name} as a stranger: {}",
                stranger.body
            );
            assert_eq!(stranger.code(), "not_found");
            // Ids that cannot exist look the same.
            let own = ("", world.owner.uuid.to_string());
            let ids = world.ids.iter().chain([&own]);
            let ids = ids.filter(|(_, id)| path.contains(id.as_str()));
            let broken = ids.fold(path.clone(), |path, (_, id)| path.replace(id, "x%00"));
            let broken = call(&world.owner.cookie, &broken, &good).await;
            assert_eq!(
                broken.status, 404,
                "{name} with a broken id: {}",
                broken.body
            );
        }
        for bad in &case.bad {
            let reply = call(&world.owner.cookie, &path, bad).await;
            assert_eq!(reply.status, 400, "{name} with {bad}: {}", reply.body);
            assert_eq!(reply.body["type"], "validation_error");
        }
        // The form without the last slash is the same endpoint.
        let short = path.trim_end_matches('/');
        let good = call(&world.owner.cookie, short, &good).await;
        assert_eq!(good.status, case.status, "{name}: {}", good.body);
        let keeps = case.method == "GET" && case.path.ends_with("/picture/");
        let control = if keeps {
            "private, max-age=86400"
        } else {
            "no-store"
        };
        assert_eq!(good.headers["cache-control"], control);
        if case.method == "DELETE" {
            let again = call(&world.owner.cookie, &path, &Value::Null).await;
            assert_eq!(again.status, 404, "{name} twice");
        }
    }
}

/// The rights, the session and the password can change after a request was checked. So
/// each change has to lock and check again. This holds the locks, takes the session or
/// the rights away, and then lets the request go on. `no_endpoint_is_forgotten` makes
/// sure that a new endpoint gets here as well.
#[tokio::test]
async fn every_change_checks_again() {
    // These need no session, or start with one that is not complete.
    let without = [
        "/api/signup/",
        "/api/login/",
        "/api/login/token/",
        "/api/logout/",
        "/api/reset/",
        "/api/reset/check/",
        "/api/reset/complete/",
    ];
    let password = || json!({ "current_password": PASSWORD });
    let token = || json!({ "token": "000000" });
    let elsewhere = ELSEWHERE
        .into_iter()
        .filter(|(_, path)| !without.contains(path));
    let elsewhere = elsewhere.map(|(method, path)| {
        let good = match path {
            "/api/signup/{token}/" => json!({}),
            path if path.ends_with("verify_email/") => token(),
            path if path.ends_with("two_factor_validate/") => token(),
            _ => password(),
        };
        case(method, path, good, 200)
    });
    // With mail, so that no endpoint is refused for the lack of it.
    let server = Server::new(true).await;
    let mut wrong = Vec::new();
    for case in cases().into_iter().chain(elsewhere) {
        if case.method == "GET" {
            continue;
        }
        let of_organization = !case.path.starts_with("/api/users/")
            && !case.path.starts_with("/api/personal_api_keys/")
            && !matches!(case.path, "/api/signup/{token}/" | "/api/organizations/");
        for rights in [false, true] {
            if rights && !of_organization {
                continue;
            }
            let world = world(&server).await;
            let organization: Uuid = world.ids[0].1.parse().unwrap();
            let owner = &world.owner;
            let mut path = world.fill(case.path);
            let mut good = world.body(&case);
            if case.path.ends_with("two_factor_validate/") {
                let secret = server.second_factor(owner.id).await;
                sqlx::query("UPDATE totp_devices SET confirmed_at = NULL WHERE user_id = $1")
                    .bind(owner.id)
                    .execute(&server.pool)
                    .await
                    .unwrap();
                good["token"] = json!(crate::support::code(&secret, 0));
            }
            if case.path == "/api/signup/{token}/" {
                let other = server.organization().await;
                let host = server.member(other, 15).await;
                let invites = format!("/api/organizations/{other}/invites/");
                let invite = json!({ "target_email": owner.email });
                server
                    .post(&host.cookie, &invites, invite)
                    .await
                    .expect(201);
                let mail = server.mail_to(&owner.email).await;
                path = format!("/api/signup/{}/", crate::support::link_token(&mail.text));
            }
            if case.path == "/api/users/{user}/invites/{invite}/" {
                sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = $1")
                    .bind(owner.id)
                    .execute(&server.pool)
                    .await
                    .unwrap();
                let other = server.organization().await;
                let host = server.member(other, 15).await;
                let invites = format!("/api/organizations/{other}/invites/");
                let invite = json!({ "target_email": owner.email });
                let made = server.post(&host.cookie, &invites, invite).await;
                let id = made.expect(201).body["id"].as_str().unwrap().to_owned();
                path = format!("/api/users/@me/invites/{id}/");
            }
            let mut db = server.pool.begin().await.unwrap();
            if rights {
                sqlx::query("SELECT 1 FROM organizations WHERE id = $1 FOR NO KEY UPDATE")
                    .bind(organization)
                    .execute(&mut *db)
                    .await
                    .unwrap();
                sqlx::query("DELETE FROM organization_members WHERE user_id = $1")
                    .bind(owner.id)
                    .execute(&mut *db)
                    .await
                    .unwrap();
            } else {
                for query in [
                    "SELECT 1 FROM users WHERE id = $1 FOR UPDATE",
                    "DELETE FROM sessions WHERE user_id = $1",
                ] {
                    let query = sqlx::query(query).bind(owner.id);
                    query.execute(&mut *db).await.unwrap();
                }
            }
            let request = server.call(&owner.cookie, case.method, &path, good);
            let reply = server.while_locked(db, request).await;
            let expected = if rights { 404 } else { 401 };
            if reply.status != expected {
                let lost = if rights { "rights" } else { "session" };
                let (method, path, status) = (case.method, case.path, reply.status);
                wrong.push(format!(
                    "{method} {path} without {lost}: {status} {}",
                    reply.body
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Endpoints of a level: a member gets 403 where an admin is needed, and an admin
/// where an owner is.
#[tokio::test]
async fn levels() {
    let server = Server::new(false).await;
    for case in cases() {
        let needed = match (case.method, case.path) {
            (_, path) if !path.contains('{') || path.starts_with("/api/users/") => continue,
            (_, path) if path.starts_with("/api/personal_api_keys/") => continue,
            ("DELETE", "/api/organizations/{organization}/") => 15,
            ("GET", path)
                if path.ends_with("/invites/")
                    || path.ends_with("/project_secret_api_keys/")
                    || path.ends_with("/project_members/")
                    || path.ends_with("/belongings/")
                    || path.starts_with("/api/organizations/{organization}/activity_log/") =>
            {
                8
            }
            ("GET", _) => 1,
            // The invite in this test is for an owner.
            ("POST", "/api/organizations/{organization}/invites/")
            | ("POST", "/api/organizations/{organization}/invites/bulk/") => 15,
            _ => 8,
        };
        for level in [1, 8, 15] {
            let world = world(&server).await;
            let organization: Uuid = world.ids[0].1.parse().unwrap();
            let project: i64 = world.ids[1].1.parse().unwrap();
            let person = server.member(organization, level).await;
            server.join(world.other, &person, 15).await;
            if level == 1 {
                server
                    .project_member(organization, project, person.id, false)
                    .await;
            }
            let path = world.fill(case.path);
            let reply = server
                .call(&person.cookie, case.method, &path, world.body(&case))
                .await;
            let expected = if level >= needed { case.status } else { 403 };
            let name = format!("{} {} with level {level}", case.method, case.path);
            assert_eq!(reply.status, expected, "{name}: {}", reply.body);
        }
    }
}

/// Keys never reach credentials, and need the scope of the endpoint.
#[tokio::test]
async fn keys_at_every_endpoint() {
    let server = Server::new(false).await;
    for case in cases() {
        let world = world(&server).await;
        let path = world.fill(case.path);
        let needs_session = case.path.contains("api_key")
            || case.path.contains("two_factor")
            || case.path.contains("login_sessions")
            || case.path.contains("password_reset")
            || case.path.ends_with("/move/")
            || case.path.ends_with("/invites/bulk/")
            || (case.path == "/api/users/{user}/picture/" && case.method != "GET")
            || matches!(
                (case.method, case.path),
                ("PATCH", "/api/users/{user}/")
                    | ("POST", "/api/users/{user}/change_email/")
                    | ("POST", "/api/users/{user}/change_email/cancel/")
                    | ("POST", "/api/organizations/")
                    | ("DELETE", "/api/organizations/{organization}/")
                    | ("POST", "/api/organizations/{organization}/invites/")
                    | ("PATCH", "/api/organizations/{organization}/members/{user}/")
                    | ("PUT", "/api/projects/{project}/members/{user}/")
            );
        let needs_session =
            needs_session && !(case.method == "GET" && case.path.contains("project_secret"));
        let owner = world.owner.id;
        let name = format!("{} {}", case.method, case.path);
        let useless = server.personal_key(owner, &["survey:write"], None, None);
        let reply = server.call(&useless.await, case.method, &path, world.body(&case));
        assert_eq!(reply.await.status, 403, "{name} without the scope");
        if case.method != "GET" {
            let read = [
                "user:read",
                "organization:read",
                "organization_member:read",
                "project:read",
                "activity_log:read",
            ];
            let read = server.personal_key(owner, &read, None, None).await;
            let reply = server.call(&read, case.method, &path, world.body(&case));
            assert_eq!(reply.await.status, 403, "{name} with a key that reads");
        }
        let all = server.personal_key(owner, &["*"], None, None).await;
        let reply = server
            .call(&all, case.method, &path, world.body(&case))
            .await;
        let expected = if needs_session { 403 } else { case.status };
        assert_eq!(
            reply.status, expected,
            "{name} with a full key: {}",
            reply.body
        );
    }
}
