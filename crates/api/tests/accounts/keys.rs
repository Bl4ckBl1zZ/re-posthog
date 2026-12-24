//! API keys: those of PostHog and our own.

use serde_json::{Value, json};

use crate::support::{As, Server, random, sha256_form};

fn vectors() -> Value {
    let file = include_str!("../../../../fixtures/migration/secrets/vectors.json");
    serde_json::from_str(file).unwrap()
}

/// The vectors belong to one user at a time, so this is one test. The user of an
/// earlier run is deleted first.
#[tokio::test]
async fn migrated_keys_work_and_get_the_new_hash() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let member = server.member(organization, 1).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let _only = server.empty_masks().await;
    // PostHog has not always stored a mask.
    let mut has_mask = false;
    for vector in vectors()["api_keys"].as_array().unwrap() {
        let part = |name: &str| vector[name].as_str().unwrap().to_owned();
        let (key, stored) = (part("prefix") + part("body").as_str(), part("stored"));
        let forms = [stored.clone(), sha256_form(&key)];
        for query in [
            "DELETE FROM personal_api_keys WHERE secure_value = ANY($1)",
            "DELETE FROM team_secret_keys WHERE secure_value = ANY($1)",
        ] {
            let delete = sqlx::query(query).bind(&forms[..]);
            delete.execute(&server.pool).await.unwrap();
        }
        let who = As::Key(key.clone());
        if part("prefix") == "phs_" {
            sqlx::query(
                "INSERT INTO team_secret_keys (team_id, secure_value, scopes)
                 VALUES ($1, $2, '{feature_flag:read}')",
            )
            .bind(teams[0])
            .bind(&stored)
            .execute(&server.pool)
            .await
            .unwrap();
            use app_core::auth::{Authorizer as _, Scope};
            let scope = Scope::read("feature_flag");
            let access = server.accounts.sdk(&who.headers(), None, scope).await;
            assert_eq!(access.unwrap().team.id.0, teams[0]);
            continue;
        }
        server
            .stored_key(member.id, &stored, &["*"], None, None)
            .await;
        let mask = format!("{}...{}", &key[..4], &key[key.len() - 4..]);
        let mask = if has_mask { mask } else { String::new() };
        server.set_mask(member.id, &mask).await;
        has_mask = !has_mask;
        // The first requests come at the same time, before the hash is replaced.
        let tries = (0..3).map(|_| server.get(&who, "/api/users/@me/"));
        for reply in futures::future::join_all(tries).await {
            assert_eq!(reply.expect(200).body["id"], member.id);
        }
        let now: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM personal_api_keys WHERE user_id = $1 AND secure_value = $2",
        )
        .bind(member.id)
        .bind(sha256_form(&key))
        .fetch_one(&server.pool)
        .await
        .unwrap();
        assert_eq!(now, 1, "{stored}");
    }
}

#[tokio::test]
async fn a_key_is_shown_once_and_can_be_changed() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 8).await;
    let (_, teams) = server.project(organization, false, 2).await;
    let path = "/api/personal_api_keys/";
    let new = json!({
        "label": "CI", "scopes": ["user:read", "project:write"], "scoped_teams": [teams[0]],
        "scoped_organizations": [], "expires_at": "2100-01-01T00:00:00Z"
    });
    let created = server
        .post(&person.cookie, path, new)
        .await
        .expect(201)
        .body;
    let value = created["value"].as_str().unwrap();
    assert!(value.starts_with("phx_") && value.len() == 47);
    assert_eq!(created["mask_value"], format!("phx_...{}", &value[43..]));
    assert!(created["scoped_organizations"].is_null());
    let one = format!("{path}{}/", created["id"].as_str().unwrap());
    let stored = server.get(&person.cookie, &one).await.expect(200).body;
    assert!(stored["value"].is_null());
    let text: String =
        sqlx::query_scalar("SELECT to_jsonb(k)::text FROM personal_api_keys k WHERE user_id = $1")
            .bind(person.id)
            .fetch_one(&server.pool)
            .await
            .unwrap();
    assert!(!text.contains(value));

    let who = As::Key(value.to_owned());
    let current = server.get(&who, "/api/personal_api_keys/@current/").await;
    assert_eq!(current.expect(200).body["label"], "CI");
    let environment = |team: i64| format!("/api/environments/{team}/");
    server.get(&who, &environment(teams[0])).await.expect(200);
    server.get(&who, &environment(teams[1])).await.expect(404);
    let projects = server.get(&who, "/api/projects/").await.expect(200).body;
    let seen = projects["results"][0]["environments"].as_array().unwrap();
    assert_eq!(seen.len(), 1);
    // Changing the project would change it for the other environment as well.
    let project = format!("/api/projects/{}/", projects["results"][0]["id"]);
    let rename = json!({ "name": "x" });
    server
        .call(&who, "PATCH", &project, rename)
        .await
        .expect(404);

    let wider = json!({ "scoped_teams": null, "scopes": ["project:read"] });
    let changed = server
        .call(&person.cookie, "PATCH", &one, wider)
        .await
        .expect(200);
    assert_eq!(changed.body["expires_at"], created["expires_at"]);
    let logged: Value = sqlx::query_scalar(
        "SELECT detail FROM activity_log
         WHERE organization_id = $1 AND scope = 'PersonalAPIKey' AND action = 'updated'",
    )
    .bind(organization)
    .fetch_one(&server.pool)
    .await
    .unwrap();
    let scopes = json!({
        "field": "scopes", "before": ["user:read", "project:write"], "after": ["project:read"]
    });
    let changes = json!([scopes, { "field": "scoped_teams" }]);
    assert_eq!(logged, json!({ "name": "CI", "changes": changes }));
    server.get(&who, &environment(teams[1])).await.expect(200);
    server.get(&who, "/api/users/@me/").await.expect(403);

    let rolled = server
        .post(&person.cookie, &format!("{one}roll/"), Value::Null)
        .await;
    let rolled = As::Key(
        rolled.expect(200).body["value"]
            .as_str()
            .unwrap()
            .to_owned(),
    );
    server.get(&who, &environment(teams[0])).await.expect(401);
    server
        .get(&rolled, &environment(teams[0]))
        .await
        .expect(200);
    server
        .call(&person.cookie, "DELETE", &one, Value::Null)
        .await
        .expect(204);
    server
        .get(&rolled, &environment(teams[0]))
        .await
        .expect(401);
}

#[tokio::test]
async fn secret_keys_of_an_environment() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let owner = server.member(organization, 15).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let path = format!("/api/environments/{}/project_secret_api_keys/", teams[0]);
    let created = server.post(&owner.cookie, &path, json!({ "label": "server" }));
    let created = created.await.expect(201).body;
    assert_eq!(created["scopes"], json!(["feature_flag:read"]));
    let who = As::Key(created["value"].as_str().unwrap().to_owned());
    let list = server.get(&owner.cookie, &path).await.expect(200).body;
    assert!(list[0]["value"].is_null() && list[0]["mask_value"] == created["mask_value"]);
    // It opens nothing of a user.
    for path in [
        "/api/users/@me/",
        "/api/organizations/",
        "/api/projects/",
        path.as_str(),
    ] {
        server.get(&who, path).await.expect(403);
    }
    use app_core::auth::{Authorizer as _, Scope};
    let check = || async {
        let scope = Scope::read("feature_flag");
        server
            .accounts
            .sdk(&who.headers(), None, scope)
            .await
            .is_ok()
    };
    assert!(check().await);
    let one = format!("{path}{}/", created["id"].as_str().unwrap());
    server
        .call(&owner.cookie, "DELETE", &one, Value::Null)
        .await
        .expect(204);
    assert!(!check().await);
}

#[tokio::test]
async fn made_up_keys_cost_little() {
    let server = Server::new(false).await;
    let person = server.person().await;
    // An old key with this mask exists, so the key is tried in the old formats.
    let old = format!("pbkdf2_sha256$260000$posthog_personal_api_key${}", random());
    server.stored_key(person.id, &old, &["*"], None, None).await;
    for wrong in ["phx_short", "x", &"y".repeat(5000)] {
        server
            .get(&As::Key(wrong.to_owned()), "/api/users/@me/")
            .await
            .expect(401);
    }
    let one = format!("phx_{}", random());
    let mask = format!("phx_...{}", &one[one.len() - 4..]);
    server.set_mask(person.id, &mask).await;
    let one = As::Key(one);
    server.get(&one, "/api/users/@me/").await.expect(401);
    // The second time it is known not to exist. Slow checks would reach their limit.
    for _ in 0..60 {
        server.get(&one, "/api/users/@me/").await.expect(401);
    }
}

#[tokio::test]
async fn other_addresses_of_posthog() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let person = server.member(organization, 8).await;
    let (_, teams) = server.project(organization, false, 1).await;
    let team = teams[0];
    let who = &person.cookie;
    for path in [
        format!("/api/projects/{team}/persons/"),
        format!("/api/environments/{team}/persons/"),
        "/api/projects/@current/persons/".into(),
        "/api/environments/@current/persons/?limit=5".into(),
        "/api/person/".into(),
        "/api/person".into(),
    ] {
        server.get(who, &path).await.expect(200);
    }
    // PostHog's documentation has this address.
    for path in [
        format!("/api/projects/{team}/query/"),
        "/api/projects/@current/query/".into(),
    ] {
        let reply = server.post(who, &path, json!({})).await;
        assert!(
            [400, 422].contains(&reply.status.as_u16()),
            "{path}: {}",
            reply.status
        );
    }
    let nobody = As::Key(format!("phx_{}", random()));
    for path in ["/api/person/", "/api/projects/@current/persons/"] {
        server.get(&nobody, path).await.expect(401);
    }
    server
        .get(who, "/api/environments/-1/persons/")
        .await
        .expect(404);
    server
        .get(who, &format!("/api/environments/{team}/nothing/"))
        .await
        .expect(404);
}
