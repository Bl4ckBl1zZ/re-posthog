//! Connecting an app as a person does it, and as someone would who wants to get in that way.

use axum::body::Body;
use axum::http::{Request, header};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::support::{As, ORIGIN, PASSWORD, Person, Reply, Server, link_token};

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const BACK: &str = "https://app.example/back";
const AUTHORIZE: &str = "/api/oauth/authorize/";

fn challenge() -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER))
}

async fn form(server: &Server, path: &str, fields: &[(&str, &str)]) -> Reply {
    let text: Vec<_> = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", encoded(value)))
        .collect();
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(text.join("&")));
    server.send(request.unwrap()).await
}

fn encoded(text: &str) -> String {
    let bytes = text.bytes().map(|byte| match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => char::from(byte).into(),
        byte => format!("%{byte:02X}"),
    });
    bytes.collect::<Vec<String>>().concat()
}

async fn register(server: &Server, uris: &[&str]) -> String {
    let body = json!({"client_name": "Helper", "redirect_uris": uris});
    let reply = server.post(&As::Nobody, "/oauth/register", body).await;
    let reply = reply.expect(201);
    assert_eq!(reply.body["token_endpoint_auth_method"], "none");
    reply.body["client_id"].as_str().unwrap().to_owned()
}

fn request(client: &str) -> Value {
    json!({
        "client_id": client,
        "redirect_uri": BACK,
        "response_type": "code",
        "code_challenge": challenge(),
        "code_challenge_method": "S256",
        "scope": "insight:read insight:write dashboard:read",
        "state": "a&b",
        "resource": format!("{ORIGIN}/mcp"),
    })
}

/// A value of the address that the browser is sent to.
fn part(url: &str, name: &str) -> Option<String> {
    let url: reqwest::Url = url.parse().unwrap();
    let mut pairs = url.query_pairs();
    let found = pairs.find(|(key, _)| key == name)?;
    Some(found.1.into_owned())
}

async fn allow(server: &Server, person: &Person, client: &str, more: Value) -> String {
    let mut body = json!({"request": request(client), "allow": true, "scopes": ["insight:read"]});
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    let reply = server.post(&person.cookie, AUTHORIZE, body).await;
    let reply = reply.expect(200);
    let url = reply.body["url"].as_str().unwrap();
    assert!(url.starts_with(&format!("{BACK}?")), "{url}");
    assert_eq!(part(url, "state").as_deref(), Some("a&b"));
    assert_eq!(part(url, "iss").as_deref(), Some(ORIGIN));
    part(url, "code").unwrap()
}

async fn exchange(server: &Server, client: &str, code: &str) -> Reply {
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", client),
        ("code", code),
        ("code_verifier", VERIFIER),
        ("redirect_uri", BACK),
        ("resource", &format!("{ORIGIN}/mcp")),
    ];
    form(server, "/oauth/token", &fields).await
}

async fn refresh(server: &Server, client: &str, token: &str) -> Reply {
    let fields = [
        ("grant_type", "refresh_token"),
        ("client_id", client),
        ("refresh_token", token),
    ];
    form(server, "/oauth/token", &fields).await
}

fn text(reply: &Reply, name: &str) -> String {
    reply.body[name].as_str().unwrap().to_owned()
}

struct Connected {
    server: Server,
    person: Person,
    organization: Uuid,
    teams: Vec<i64>,
    client: String,
    access: String,
    refresh: String,
}

async fn connected(more: Value) -> Connected {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let person = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 2).await;
    let client = register(&server, &[BACK]).await;
    let code = allow(&server, &person, &client, more).await;
    let reply = exchange(&server, &client, &code).await.expect(200);
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let (access, refresh) = (text(&reply, "access_token"), text(&reply, "refresh_token"));
    assert!(access.starts_with("pha_"));
    Connected {
        server,
        person,
        organization,
        teams,
        client,
        access,
        refresh,
    }
}

impl Connected {
    async fn status(&self, token: &str) -> u16 {
        let who = As::Key(token.to_owned());
        self.server
            .get(&who, "/api/users/@me/")
            .await
            .status
            .as_u16()
    }
}

#[tokio::test]
async fn tells_clients_where_everything_is() {
    let server = Server::new(false).await;
    let path = "/.well-known/oauth-protected-resource/mcp";
    let reply = server.get(&As::Nobody, path).await.expect(200);
    assert_eq!(reply.body["resource"], format!("{ORIGIN}/mcp"));
    assert_eq!(reply.body["authorization_servers"], json!([ORIGIN]));
    let path = "/.well-known/oauth-authorization-server";
    let reply = server.get(&As::Nobody, path).await.expect(200);
    assert_eq!(reply.body["issuer"], ORIGIN);
    assert_eq!(
        reply.body["code_challenge_methods_supported"],
        json!(["S256"])
    );
    assert_eq!(reply.body["client_id_metadata_document_supported"], true);
    for name in ["token", "registration", "revocation"] {
        let url = reply.body[format!("{name}_endpoint")].as_str().unwrap();
        let path = url.strip_prefix(ORIGIN).unwrap();
        let there = server.post(&As::Nobody, path, json!({})).await;
        assert_ne!(there.status, 404, "{path}");
    }
}

#[tokio::test]
async fn connects_an_app() {
    let app = connected(json!({})).await;
    let server = &app.server;
    let who = As::Key(app.access.clone());
    // It is the user, with what they allowed and the names that every app needs.
    let me = server.get(&who, "/api/users/@me/").await.expect(200);
    assert_eq!(me.body["email"], app.person.email);
    let team = app.teams[0];
    let insights = format!("/api/projects/{team}/insights/");
    server.get(&who, &insights).await.expect(200);
    let body = json!({"name": "x"});
    server.post(&who, &insights, body).await.expect(403);
    let dashboards = format!("/api/projects/{team}/dashboards/");
    server.get(&who, &dashboards).await.expect(403);

    // It can see itself, but no keys or other apps, and it cannot make any.
    let path = "/api/personal_api_keys/@current/";
    let own = server.get(&who, path).await.expect(200);
    assert!(text(&own, "id").starts_with("oauth:"));
    let scopes = json!(["insight:read", "project:read", "user:read"]);
    assert_eq!(own.body["scopes"], scopes);
    for path in ["/api/personal_api_keys/", "/api/oauth/apps/"] {
        server.get(&who, path).await.expect(403);
    }
    let body = json!({"label": "x", "scopes": ["*"]});
    let more = server.post(&who, "/api/personal_api_keys/", body).await;
    more.expect(403);
    let body = json!({"request": request(&app.client), "allow": true, "scopes": ["insight:read"]});
    server.post(&who, AUTHORIZE, body).await.expect(403);

    let body = json!({"token": app.access});
    let what = server.post(&who, "/oauth/introspect", body.clone()).await;
    let what = what.expect(200);
    assert_eq!(what.body["active"], true);
    assert_eq!(what.body["client_name"], "Helper");
    server
        .post(&As::Nobody, "/oauth/introspect", body)
        .await
        .expect(401);
    let info = server.get(&who, "/oauth/userinfo").await.expect(200);
    assert_eq!(info.body["email"], app.person.email);
    server
        .get(&app.person.cookie, "/oauth/userinfo")
        .await
        .expect(401);

    // The person sees it, and nobody else does.
    let list = server.get(&app.person.cookie, "/api/oauth/apps/").await;
    let list = list.expect(200);
    assert_eq!(list.body[0]["name"], "Helper");
    assert!(!list.body.to_string().contains(&app.access));
    let place = format!("/api/oauth/apps/{}/", list.body[0]["id"].as_str().unwrap());
    let other = server.person().await;
    let delete = async |who: &As| server.call(who, "DELETE", &place, Value::Null).await;
    delete(&other.cookie).await.expect(404);
    delete(&who).await.expect(403);
    delete(&app.person.cookie).await.expect(204);
    assert_eq!(app.status(&app.access).await, 401);
    refresh(server, &app.client, &app.refresh).await.expect(400);
}

#[tokio::test]
async fn stays_within_the_chosen_projects() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let (_, others) = server.project(organization, false, 1).await;
    let client = register(&server, &[BACK]).await;
    let (team, other) = (teams[0], others[0]);
    let wrong = json!({"request": request(&client), "allow": true, "scopes": ["insight:read"],
        "scoped_teams": [team], "default_team": other});
    server
        .post(&person.cookie, AUTHORIZE, wrong)
        .await
        .expect(400);
    let chosen = json!({"scoped_teams": [team], "default_team": team});
    let code = allow(&server, &person, &client, chosen).await;
    let reply = exchange(&server, &client, &code).await.expect(200);
    let who = As::Key(text(&reply, "access_token"));
    let insights = |team: i64| format!("/api/projects/{team}/insights/");
    server.get(&who, &insights(team)).await.expect(200);
    server.get(&who, &insights(other)).await.expect(404);
    let own = server.get(&who, "/api/personal_api_keys/@current/").await;
    assert_eq!(own.body["default_team"], team);

    // Nobody can give an app a project that is not theirs.
    let stranger = server.person().await;
    let body = json!({"request": request(&client), "allow": true, "scopes": ["insight:read"],
        "scoped_teams": [team]});
    server
        .post(&stranger.cookie, AUTHORIZE, body)
        .await
        .expect(400);

    // Rights end with those of the user.
    sqlx::query("DELETE FROM organization_members WHERE user_id = $1")
        .bind(person.id)
        .execute(&server.pool)
        .await
        .unwrap();
    server.get(&who, &insights(team)).await.expect(404);
}

#[tokio::test]
async fn a_code_works_once_and_only_for_its_client() {
    let app = connected(json!({})).await;
    let server = &app.server;
    let code = allow(server, &app.person, &app.client, json!({})).await;
    let other = register(server, &[BACK]).await;
    exchange(server, &other, &code).await.expect(400);
    let url = format!("{BACK}/other");
    for (name, value) in [
        ("code_verifier", "a".repeat(43)),
        ("code_verifier", challenge()),
        ("redirect_uri", url),
        ("resource", "https://other.example/mcp".into()),
        ("client_id", String::new()),
    ] {
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("client_id", app.client.as_str()),
            ("code", &code),
            ("code_verifier", VERIFIER),
        ];
        fields.retain(|(old, _)| *old != name);
        fields.push((name, &value));
        let reply = form(server, "/oauth/token", &fields).await;
        assert_eq!(reply.status, 400, "{name}={value}");
    }
    let reply = exchange(server, &app.client, &code).await.expect(200);
    let access = text(&reply, "access_token");
    assert_eq!(app.status(&access).await, 200);
    // Somebody has it a second time: nobody goes on with it.
    let again = exchange(server, &app.client, &code).await.expect(400);
    assert_eq!(again.body["error"], "invalid_grant");
    assert_eq!(app.status(&access).await, 401);
    // The first connection was another one.
    assert_eq!(app.status(&app.access).await, 200);

    let late = allow(server, &app.person, &app.client, json!({})).await;
    sqlx::query("UPDATE oauth_codes SET expires_at = now() WHERE used_at IS NULL")
        .execute(&server.pool)
        .await
        .unwrap();
    exchange(server, &app.client, &late).await.expect(400);
}

#[tokio::test]
async fn refresh_tokens_rotate() {
    let app = connected(json!({"scopes": ["insight:write"]})).await;
    let server = &app.server;
    // It opens nothing itself.
    assert_eq!(app.status(&app.refresh).await, 401);
    refresh(server, &app.access, &app.refresh).await.expect(400);
    let second = refresh(server, &app.client, &app.refresh).await.expect(200);
    assert_ne!(text(&second, "refresh_token"), app.refresh);
    // Asked twice at the same moment: no thief.
    refresh(server, &app.client, &app.refresh).await.expect(400);
    assert_eq!(app.status(&text(&second, "access_token")).await, 200);

    // Fewer scopes are possible, more are not.
    let ask = async |scope: &str| {
        let token = text(&second, "refresh_token");
        let fields = [
            ("grant_type", "refresh_token"),
            ("client_id", app.client.as_str()),
            ("refresh_token", token.as_str()),
            ("scope", scope),
        ];
        form(server, "/oauth/token", &fields).await
    };
    for more in ["dashboard:read", "*", "insight:read dashboard:read"] {
        assert_eq!(ask(more).await.expect(400).body["error"], "invalid_scope");
    }
    let third = ask("insight:read user:read").await.expect(200);
    let who = As::Key(text(&third, "access_token"));
    let insights = format!("/api/projects/{}/insights/", app.teams[0]);
    server.get(&who, &insights).await.expect(200);
    server
        .post(&who, &insights, json!({"name": "x"}))
        .await
        .expect(403);

    // Later the first one comes again.
    sqlx::query(
        "UPDATE oauth_tokens SET used_at = now() - interval '1 minute' WHERE used_at IS NOT NULL",
    )
    .execute(&server.pool)
    .await
    .unwrap();
    refresh(server, &app.client, &app.refresh).await.expect(400);
    for token in [
        &text(&second, "access_token"),
        &text(&third, "access_token"),
    ] {
        assert_eq!(app.status(token).await, 401);
    }
    let last = text(&third, "refresh_token");
    refresh(server, &app.client, &last).await.expect(400);
}

/// Each new pair leaves rows for a month.
#[tokio::test]
async fn one_app_cannot_ask_for_new_tokens_without_end() {
    let app = connected(json!({})).await;
    let server = &app.server;
    let mut token = app.refresh.clone();
    // The clock of the tests stands still.
    for _ in 0..60 {
        let reply = refresh(server, &app.client, &token).await.expect(200);
        token = text(&reply, "refresh_token");
    }
    let reply = refresh(server, &app.client, &token).await.expect(429);
    assert_eq!(reply.body["error"], "temporarily_unavailable");
    // It was not used up, and the app is still connected.
    let used = "SELECT count(*) FROM oauth_tokens t JOIN oauth_grants g ON g.id = t.grant_id
         WHERE g.user_id = $1 AND t.is_refresh AND t.used_at IS NULL";
    let left: i64 = sqlx::query_scalar(used)
        .bind(app.person.id)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    assert_eq!(left, 1);
}

/// Where the person is at the moment is nothing for an app that may not go there.
#[tokio::test]
async fn an_app_for_one_project_learns_no_other_place() {
    let app = connected(json!({})).await;
    let server = &app.server;
    sqlx::query("UPDATE users SET last_organization_id = $2, last_team_id = $3 WHERE id = $1")
        .bind(app.person.id)
        .bind(app.organization)
        .bind(app.teams[1])
        .execute(&server.pool)
        .await
        .unwrap();
    let who = As::Key(app.access.clone());
    let ask = async || {
        let body = json!({"token": app.access});
        let reply = server.post(&who, "/oauth/introspect", body).await;
        reply.expect(200).body
    };
    let all = ask().await;
    assert_eq!(all["current_team_id"], app.teams[1]);
    assert_eq!(all["current_organization_id"], json!(app.organization));
    sqlx::query("UPDATE oauth_grants SET scoped_teams = ARRAY[$2::bigint] WHERE user_id = $1")
        .bind(app.person.id)
        .bind(app.teams[0])
        .execute(&server.pool)
        .await
        .unwrap();
    let one = ask().await;
    assert_eq!(one["active"], true);
    assert!(one["current_team_id"].is_null(), "{one}");
    assert!(one["current_organization_id"].is_null(), "{one}");
}

#[tokio::test]
async fn sends_nothing_to_addresses_it_does_not_know() {
    let server = Server::new(false).await;
    let person = server.person().await;
    for wrong in [
        "http://app.example/",
        "javascript:alert(1)",
        "https://a.example/#x",
    ] {
        let body = json!({"redirect_uris": [wrong]});
        let reply = server.post(&As::Nobody, "/oauth/register", body).await;
        assert_eq!(reply.expect(400).body["error"], "invalid_redirect_uri");
    }
    let client = register(&server, &[BACK]).await;
    let with = |name: &str, value: Value| {
        let mut request = request(&client);
        request[name] = value;
        json!({"request": request, "allow": true, "scopes": ["insight:read"]})
    };
    // The page shows these, and no address comes back.
    for (name, value) in [
        ("redirect_uri", json!("https://evil.example/back")),
        ("redirect_uri", json!("https://app.example/back?x=1")),
        ("client_id", json!("app_unknown")),
        ("client_id", json!("https://127.0.0.1/client.json")),
        ("client_id", json!("http://app.example/client.json")),
    ] {
        let reply = server
            .post(&person.cookie, AUTHORIZE, with(name, value.clone()))
            .await;
        assert!(reply.body["url"].is_null(), "{name}={value}");
        reply.expect(400);
    }
    // These the app is told, without a code.
    for (name, value, error) in [
        ("response_type", json!("token"), "unsupported_response_type"),
        ("code_challenge_method", json!("plain"), "invalid_request"),
        ("code_challenge_method", Value::Null, "invalid_request"),
        ("code_challenge", Value::Null, "invalid_request"),
        (
            "resource",
            json!("https://other.example/mcp"),
            "invalid_target",
        ),
    ] {
        let reply = server
            .post(&person.cookie, AUTHORIZE, with(name, value))
            .await;
        let url = text(&reply.expect(200), "url");
        assert_eq!(part(&url, "error").as_deref(), Some(error), "{url}");
        assert_eq!(part(&url, "code"), None);
        assert_eq!(part(&url, "iss").as_deref(), Some(ORIGIN));
    }
    let mut no = with("scope", Value::Null);
    no["allow"] = false.into();
    let reply = server.post(&person.cookie, AUTHORIZE, no).await.expect(200);
    let error = part(&text(&reply, "url"), "error");
    assert_eq!(error.as_deref(), Some("access_denied"));
    for scopes in [
        json!(["*"]),
        json!(["dashboard:write"]),
        json!(["cohort:read"]),
    ] {
        let mut body = with("state", json!("x"));
        body["scopes"] = scopes;
        server
            .post(&person.cookie, AUTHORIZE, body)
            .await
            .expect(400);
    }
}

/// Strangers can register as often as they have addresses, and must not fill the disk.
#[tokio::test]
async fn only_so_many_wait_for_someone() {
    let server = Server::new(false).await;
    let mark = Uuid::new_v4().simple().to_string();
    // Older than those of all other tests, which share the database. The oldest is in use.
    sqlx::query(
        "INSERT INTO oauth_clients (id, name, redirect_uris, is_document, created_at, used_at)
         SELECT 'app_' || $1 || n, 'x', '{https://app.example/}', false,
             timestamptz '2000-01-01' + make_interval(secs => n),
             CASE WHEN n = 0 THEN timestamptz '2000-01-02' END
         FROM generate_series(0, 5010) n",
    )
    .bind(&mark)
    .execute(&server.pool)
    .await
    .unwrap();
    let new = register(&server, &[BACK]).await;
    let has = async |id: String| -> bool {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM oauth_clients WHERE id = $1)")
            .bind(id)
            .fetch_one(&server.pool)
            .await
            .unwrap()
    };
    assert!(has(new).await);
    assert!(has(format!("app_{mark}0")).await);
    assert!(!has(format!("app_{mark}1")).await);
    let left = "SELECT count(*) FROM oauth_clients WHERE used_at IS NULL AND NOT is_document";
    let left: i64 = sqlx::query_scalar(left)
        .fetch_one(&server.pool)
        .await
        .unwrap();
    // Other tests may be registering.
    assert!(left <= 5100, "{left}");
    sqlx::query("DELETE FROM oauth_clients WHERE starts_with(id, 'app_' || $1)")
        .bind(&mark)
        .execute(&server.pool)
        .await
        .unwrap();
    let long = format!("https://app.example/{}", "a".repeat(1500));
    let body = json!({"redirect_uris": [long, long, long]});
    let reply = server.post(&As::Nobody, "/oauth/register", body).await;
    assert_eq!(reply.expect(400).body["error"], "invalid_redirect_uri");
}

#[tokio::test]
async fn only_the_page_of_this_server_connects() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let client = register(&server, &[BACK]).await;
    let body = json!({"request": request(&client), "allow": true, "scopes": ["insight:read"]});
    server
        .post(&As::Nobody, AUTHORIZE, body.clone())
        .await
        .expect(401);
    let As::Cookie(cookie) = &person.cookie else {
        unreachable!()
    };
    for origin in [None, Some("https://evil.example")] {
        let mut request = Request::post(AUTHORIZE)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        server.send(request).await.expect(403);
    }
    let page = Request::get("/oauth/authorize?client_id=x").header(header::ACCEPT, "text/html");
    let page = server.send(page.body(Body::empty()).unwrap()).await;
    // Without a built web app there is no page.
    if page.status == 200 {
        let policy = page.headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap();
        assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
    }
}

/// A token asks for no second factor, so someone who has to set one up gets none.
#[tokio::test]
async fn a_second_factor_that_is_due_comes_first() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let client = register(&server, &[BACK]).await;
    sqlx::query("UPDATE users SET second_factor_due = true WHERE id = $1")
        .bind(person.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let body = json!({"request": request(&client), "allow": true, "scopes": ["insight:read"]});
    let reply = server.post(&person.cookie, AUTHORIZE, body.clone()).await;
    assert!(reply.expect(403).body["url"].is_null());
    let mut no = body;
    no["allow"] = false.into();
    server.post(&person.cookie, AUTHORIZE, no).await.expect(200);
    // Nor by a key that they make themselves.
    let keys = "/api/personal_api_keys/";
    let key = json!({"label": "Around it", "scopes": ["insight:read"]});
    let made = server.post(&person.cookie, keys, key.clone()).await;
    assert!(made.expect(403).body["value"].is_null());
    server.second_factor(person.id).await;
    allow(&server, &person, &client, json!({})).await;
    server.post(&person.cookie, keys, key).await.expect(201);
}

#[tokio::test]
async fn programs_on_the_computer_choose_their_port() {
    let server = Server::new(false).await;
    let person = server.person().await;
    let client = register(&server, &["http://127.0.0.1/callback"]).await;
    let mut request = request(&client);
    request["redirect_uri"] = json!("http://127.0.0.1:4711/callback");
    let query = request.as_object().unwrap().iter();
    let query = query.map(|(name, value)| format!("{name}={}", encoded(value.as_str().unwrap())));
    let query = query.collect::<Vec<_>>().join("&");
    let page = server.get(&person.cookie, &format!("{AUTHORIZE}?{query}"));
    let page = page.await.expect(200);
    assert_eq!(page.body["redirect_host"], "127.0.0.1:4711");
    assert_eq!(page.body["redirect_target"], "computer");
    assert!(page.body["app"]["host"].is_null());
    let body = json!({"request": request, "allow": true, "scopes": ["insight:read"]});
    let reply = server
        .post(&person.cookie, AUTHORIZE, body)
        .await
        .expect(200);
    assert!(text(&reply, "url").starts_with("http://127.0.0.1:4711/callback?code="));
}

#[tokio::test]
async fn apps_with_a_document_need_no_registration() {
    let server = Server::new(false).await;
    let person = server.person().await;
    // As if it had been read before. Reading itself is tested where it is done.
    let client = format!("https://app.example/{}.json", person.uuid);
    sqlx::query(
        "INSERT INTO oauth_clients (id, name, redirect_uris, is_document)
         VALUES ($1, 'Helper', $2, true)",
    )
    .bind(&client)
    .bind([BACK].map(str::to_owned).to_vec())
    .execute(&server.pool)
    .await
    .unwrap();
    let code = allow(&server, &person, &client, json!({})).await;
    exchange(&server, &client, &code).await.expect(200);
    // The next day it is read again, and there is no such site.
    sqlx::query("UPDATE oauth_clients SET checked_at = now() - interval '2 days' WHERE id = $1")
        .bind(&client)
        .execute(&server.pool)
        .await
        .unwrap();
    let body = json!({"request": request(&client), "allow": true, "scopes": ["insight:read"]});
    server
        .post(&person.cookie, AUTHORIZE, body)
        .await
        .expect(400);
}

#[tokio::test]
async fn revoking_and_a_new_password_end_it() {
    let app = connected(json!({})).await;
    let server = &app.server;
    // Another client cannot.
    let other = register(server, &[BACK]).await;
    let fields = [("token", app.refresh.as_str()), ("client_id", &other)];
    form(server, "/oauth/revoke", &fields).await.expect(200);
    assert_eq!(app.status(&app.access).await, 200);
    form(server, "/oauth/revoke", &[("token", "nothing")])
        .await
        .expect(200);
    let fields = [("token", app.refresh.as_str()), ("client_id", &app.client)];
    form(server, "/oauth/revoke", &fields).await.expect(200);
    assert_eq!(app.status(&app.access).await, 401);

    let code = allow(server, &app.person, &app.client, json!({})).await;
    let reply = exchange(server, &app.client, &code).await.expect(200);
    let access = text(&reply, "access_token");
    let ask = json!({"email": app.person.email});
    server
        .post(&As::Nobody, "/api/reset/", ask)
        .await
        .expect(200);
    let mail = server.next_mail_to(&app.person.email, 0).await;
    let body = json!({"token": link_token(&mail.text), "password": format!("{PASSWORD} new")});
    let done = server.post(&As::Nobody, "/api/reset/complete/", body);
    done.await.expect(200);
    assert_eq!(app.status(&access).await, 401);
}

/// Whoever had a session could connect an app, which must not outlast it.
#[tokio::test]
async fn a_password_changed_in_the_settings_ends_it() {
    let app = connected(json!({})).await;
    let server = &app.server;
    let body = json!({"password": format!("{PASSWORD} new"), "current_password": PASSWORD});
    let done = server.call(&app.person.cookie, "PATCH", "/api/users/@me/", body);
    done.await.expect(200);
    assert_eq!(app.status(&app.access).await, 401);
    refresh(server, &app.client, &app.refresh).await.expect(400);
}

/// What an app may change is checked again when it does, like that of a key.
#[tokio::test]
async fn a_change_waits_for_what_disconnects_the_app() {
    let app = connected(json!({"scopes": ["insight:read"]})).await;
    let server = &app.server;
    sqlx::query("UPDATE oauth_grants SET scopes = '{project:write}' WHERE user_id = $1")
        .bind(app.person.id)
        .execute(&server.pool)
        .await
        .unwrap();
    let place = format!("/api/environments/{}/", app.teams[0]);
    let who = As::Key(app.access.clone());
    let change = async |name: &str| {
        let body = json!({"name": name});
        server.call(&who, "PATCH", &place, body).await
    };
    change("one").await.expect(200);
    let mut db = server.pool.begin().await.unwrap();
    let hold = sqlx::query("SELECT 1 FROM organizations WHERE id = $1 FOR UPDATE");
    hold.bind(app.organization).execute(&mut *db).await.unwrap();
    let gone = sqlx::query("DELETE FROM oauth_grants WHERE user_id = $1");
    gone.bind(app.person.id).execute(&mut *db).await.unwrap();
    server.while_locked(db, change("two")).await.expect(401);
}
