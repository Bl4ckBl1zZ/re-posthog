//! The management API, against the lane's database.
#![allow(clippy::unwrap_used)]

use app_core::auth::{Authorizer, ProjectAccess, Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use app_core::teams::Team;
use app_core::testing;
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

struct Api {
    context: Context,
    router: Router,
    team: Team,
    /// Another project, which the caller can use too.
    second: Team,
    /// A project of somebody else.
    foreign: Team,
}

impl Api {
    async fn start() -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let second = testing::new_team(&context).await;
        let foreign = testing::new_team(&context).await;
        let context = testing::context_with(vec![team.clone(), second.clone(), foreign.clone()]);
        let router = app_flags::routes()
            .split_for_parts()
            .0
            .with_state(context.clone());
        Self {
            context,
            router,
            team,
            second,
            foreign,
        }
    }

    async fn send(&self, auth: Option<&str>, method: &str, path: &str, body: &str) -> (u16, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let request = request.header("content-type", "application/json");
        let request = request.body(Body::from(body.to_owned())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    fn auth(&self) -> String {
        format!("Test {},{}", self.team.id, self.second.id)
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/projects/{}/feature_flags{rest}", self.team.id)
    }

    async fn call(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        self.send(
            Some(&self.auth()),
            method,
            &self.path(rest),
            &body.to_string(),
        )
        .await
    }

    async fn get(&self, rest: &str) -> Value {
        let (status, body) = self.call("GET", rest, Value::Null).await;
        assert_eq!(status, 200, "{rest}: {body}");
        body
    }

    async fn create(&self, flag: Value) -> Value {
        let (status, body) = self.call("POST", "", flag).await;
        assert_eq!(status, 201, "{body}");
        body
    }

    async fn patch(&self, id: &Value, change: Value) -> Value {
        let (status, body) = self.call("PATCH", &format!("/{id}"), change).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// The text of the error that a change gives.
    async fn refused(&self, method: &str, rest: &str, body: Value) -> String {
        let (status, body) = self.call(method, rest, body).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["type"], "validation_error");
        body["detail"].as_str().unwrap().to_owned()
    }

    async fn evaluate(&self, team: &Team, distinct_id: &str) -> Value {
        let body = json!({"token": team.api_token, "distinct_id": distinct_id});
        let (status, body) = self
            .send(None, "POST", "/flags/?v=2", &body.to_string())
            .await;
        assert_eq!(status, 200);
        assert_eq!(body["errorsWhileComputingFlags"], false, "{body}");
        body["flags"].clone()
    }

    /// Also when other flags cannot be read.
    async fn evaluate_key(&self, key: &str) -> Value {
        let body = json!({"token": self.team.api_token, "distinct_id": "user"});
        let body = body.to_string();
        let (_, answer) = self.send(None, "POST", "/flags/?v=2", &body).await;
        answer["flags"][key]["enabled"].clone()
    }

    async fn person(&self, distinct_id: &str, properties: Value) -> uuid::Uuid {
        sqlx::query_scalar(
            "WITH p AS (INSERT INTO persons (team_id, uuid, properties, created_at) \
               VALUES ($1, gen_random_uuid(), $2, now()) RETURNING id, uuid), \
             d AS (INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
               SELECT $1, $3, id FROM p) SELECT uuid FROM p",
        )
        .bind(self.team.id)
        .bind(properties)
        .bind(distinct_id)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn cohort(&self, team: &Team, name: &str, is_static: bool, filters: Value) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO cohorts (project_id, name, is_static, filters) VALUES ($1, $2, $3, $4) \
             RETURNING id",
        )
        .bind(team.project_id)
        .bind(name)
        .bind(is_static)
        .bind(filters)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }
}

impl Api {
    /// Runs the job until no change of this team is due. A job of another test that shares
    /// the database can look at one of ours and hold it for a moment.
    async fn apply_due(&self) {
        let start = std::time::Instant::now();
        loop {
            let stop = CancellationToken::new();
            let jobs = app_flags::jobs();
            let result = jobs[0].run(&self.context, Value::Null, stop).await;
            result.unwrap();
            let left: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM scheduled_flag_changes s JOIN feature_flags f \
                 ON f.id = s.flag_id WHERE f.team_id = $1 AND s.executed_at IS NULL \
                 AND s.run_at <= now()",
            )
            .bind(self.team.id)
            .fetch_one(&self.context.postgres)
            .await
            .unwrap();
            if left == 0 {
                return;
            }
            assert!(
                start.elapsed().as_secs() < 20,
                "{left} changes are still due"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    async fn schedule(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        let path = format!("/api/projects/{}/scheduled_changes{rest}", self.team.id);
        self.send(Some(&self.auth()), method, &path, &body.to_string())
            .await
    }
}

fn everybody() -> Value {
    json!({"groups": [{"properties": [], "rollout_percentage": 100}]})
}

fn when(property: Value) -> Value {
    json!({"groups": [{"properties": [property], "rollout_percentage": 100}]})
}

fn needs(flag: &Value) -> Value {
    let id = flag["id"].to_string();
    when(json!({"key": id, "type": "flag", "value": true, "operator": "flag_evaluates_to"}))
}

#[tokio::test]
async fn create_change_delete_restore() {
    let api = Api::start().await;
    let flag = api
        .create(json!({
            "key": "one", "name": "First", "filters": everybody(), "tags": ["B", " a ", "b"],
            "evaluation_contexts": ["Web"],
        }))
        .await;
    assert_eq!(flag["version"], 1);
    assert_eq!(flag["active"], true);
    assert_eq!(flag["tags"], json!(["a", "b"]));
    assert_eq!(flag["evaluation_contexts"], json!(["web"]));
    assert_eq!(flag["status"], "ACTIVE");
    assert_eq!(flag["created_by"]["email"], "user1@example.com");
    assert_eq!(
        flag["filters"]["groups"][0]["aggregation_group_type_index"],
        Value::Null
    );
    let id = &flag["id"];
    assert_eq!(api.get(&format!("/{id}/")).await, flag, "with a slash too");
    assert_eq!(api.evaluate(&api.team, "x").await["one"]["enabled"], true);

    // The next request sees the change.
    let changed = api
        .patch(id, json!({"active": false, "name": "Changed"}))
        .await;
    assert_eq!(changed["version"], 2);
    assert_eq!(changed["filters"], flag["filters"]);
    assert_eq!(api.evaluate(&api.team, "x").await, json!({}));

    // Given keys of the filters replace the stored ones, the others stay.
    let payload = json!({"filters": {"payloads": {"true": {"a": 1}}}});
    let changed = api.patch(id, payload).await;
    assert_eq!(changed["filters"]["payloads"], json!({"true": "{\"a\":1}"}));
    assert_eq!(changed["filters"]["groups"], flag["filters"]["groups"]);
    assert_eq!(
        api.patch(id, json!({"filters": {}})).await["filters"],
        changed["filters"]
    );
    let cleared = api.patch(id, json!({"filters": {"groups": []}})).await;
    assert_eq!(cleared["filters"]["groups"], json!([]));

    let (status, body) = api.call("DELETE", &format!("/{id}"), Value::Null).await;
    assert_eq!((status, &body["code"]), (405, &json!("method_not_allowed")));
    let deleted = api.patch(id, json!({"deleted": true})).await;
    assert_eq!(
        (&deleted["deleted"], &deleted["status"]),
        (&json!(true), &json!("DELETED"))
    );
    assert_eq!(api.get("").await["count"], 0);
    assert_eq!(api.get("?deleted=true").await["count"], 1);
    // The key is free again, and then taken.
    let other = api
        .create(json!({"key": "one", "filters": everybody()}))
        .await;
    let text = api
        .refused("PATCH", &format!("/{id}"), json!({"deleted": false}))
        .await;
    assert_eq!(text, "There is already a feature flag with this key.");
    api.patch(&other["id"], json!({"deleted": true})).await;
    assert_eq!(
        api.patch(id, json!({"deleted": false})).await["deleted"],
        false
    );

    let activity = api.get(&format!("/{id}/activity?limit=3")).await;
    let actions: Vec<_> = activity["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| &entry["activity"])
        .collect();
    assert_eq!(actions, ["restored", "deleted", "updated"]);
    assert_eq!(activity["total_count"], 7);
    assert!(activity["next"].is_string());
    let change = json!([{"type": "FeatureFlag", "action": "changed", "field": "deleted",
        "before": true, "after": false}]);
    assert_eq!(
        activity["results"][0]["detail"],
        json!({"name": "one", "changes": change, "version": 7})
    );
    assert_eq!(activity["results"][0]["user"]["email"], "user1@example.com");
    let all = api.get("/activity?limit=100").await;
    assert_eq!(all["total_count"], 9);
    // More people can read the log itself, so it has no values.
    let logged: Vec<String> =
        sqlx::query_scalar("SELECT detail::text FROM activity_log WHERE team_id = $1")
            .bind(api.team.id)
            .fetch_all(&api.context.postgres)
            .await
            .unwrap();
    assert!(!logged.concat().contains("rollout_percentage"));
    api.refused("GET", "/activity?limit=0", Value::Null).await;
}

#[tokio::test]
async fn invalid_input() {
    let api = Api::start().await;
    api.create(json!({"key": "taken", "filters": everybody()}))
        .await;
    let groups = "Feature flags must have at least one condition set (group).";
    for (body, expected) in [
        (json!({"filters": everybody()}), "This field is required."),
        (
            json!({"key": "", "filters": everybody()}),
            "This field may not be blank.",
        ),
        (
            json!({"key": "a b", "filters": everybody()}),
            "Only letters, numbers, hyphens (-) & underscores (_) are allowed.",
        ),
        (
            json!({"key": "taken", "filters": everybody()}),
            "There is already a feature flag with this key.",
        ),
        (json!({"key": "x"}), groups),
        (json!({"key": "x", "filters": {}}), groups),
        (
            json!({"key": "x", "filters": {"groups": 1}}),
            "groups: Expected a list of items but got type \"int\".",
        ),
        (
            json!({"key": "x", "filters": everybody(), "evaluation_runtime": "edge"}),
            "\"edge\" is not a valid choice.",
        ),
        (
            json!({"key": "x", "filters": everybody(), "archived": true}),
            "Cannot archive an enabled feature flag. Disable it first, or send active: false in the \
          same request.",
        ),
        (
            json!({"key": "x", "filters": everybody(), "has_encrypted_payloads": true}),
            "Encrypted payloads require the flag to be a remote configuration.",
        ),
        (
            json!({"key": "x", "filters": everybody(), "ensure_experience_continuity": true,
                "bucketing_identifier": "device_id"}),
            "Cannot enable 'persist across authentication steps' when using device ID bucketing. \
          These features are incompatible.",
        ),
        (
            json!({"key": "x", "filters": when(json!({"key": "id", "type": "cohort", "value": 1}))}),
            "Cohort with id 1 does not exist",
        ),
        (
            json!({"key": "x", "filters": when(json!({"key": "999", "type": "flag", "value": true,
                "operator": "flag_evaluates_to"}))}),
            "Flag dependency references non-existent flag with ID 999",
        ),
        (
            json!({"key": "x", "filters": when(json!({"key": "taken", "type": "flag", "value": true,
                "operator": "flag_evaluates_to"}))}),
            "Flag dependencies must reference flag IDs (integers), not flag keys. Invalid reference: \
          'taken'",
        ),
    ] {
        assert_eq!(
            api.refused("POST", "", body.clone()).await,
            expected,
            "{body}"
        );
    }
    let auth = api.auth();
    for body in [
        "",
        "{",
        "[1]",
        "{\"key\": 1}",
        "{\"key\": \"a\\u0000\"}",
        "{\"filters\": []}",
    ] {
        let (status, answer) = api.send(Some(&auth), "POST", &api.path(""), body).await;
        assert_eq!(
            (status, &answer["code"]),
            (400, &json!("parse_error")),
            "{body}"
        );
    }
    let (status, _) = api.call("GET", "/abc", Value::Null).await;
    assert_eq!(status, 404);
    for query in [
        "?order=filters",
        "?type=x",
        "?ids=a",
        "?tags=x",
        "?limit=x",
        "?offset=-1",
    ] {
        api.refused("GET", query, Value::Null).await;
    }
    assert_eq!(api.get("").await["count"], 1, "nothing else was stored");
}

#[tokio::test]
async fn access() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let id = &flag["id"];
    let one = format!("/{id}");
    let schedule = format!("/api/projects/{}/scheduled_changes", api.team.id);
    let body = json!({"key": "b", "filters": everybody(), "condition": {}, "distinct_id": "x",
                      "target_project_ids": [api.second.id], "record_id": id.to_string(),
                      "ids": [id], "tags": ["x"], "action": "add", "version": 1,
                      "model_name": "FeatureFlag", "scheduled_at": "2030-01-01T00:00:00Z",
                      "payload": {"operation": "update_status", "value": false}});
    let body = body.to_string();
    let endpoints = [
        ("GET", api.path(""), false),
        ("POST", api.path(""), true),
        ("GET", api.path(&one), false),
        ("PATCH", api.path(&one), true),
        ("GET", api.path(&format!("{one}/activity")), false),
        ("GET", api.path("/activity"), false),
        ("POST", api.path(&format!("{one}/copy")), true),
        ("POST", api.path(&format!("{one}/restore_version")), true),
        ("GET", api.path(&format!("{one}/dependent_flags")), false),
        ("GET", api.path(&format!("{one}/related_insights")), false),
        ("GET", api.path("/matching_ids"), false),
        (
            "GET",
            api.path("/across_projects?keys=%5B%22a%22%5D"),
            false,
        ),
        ("POST", api.path("/bulk_update_tags"), true),
        ("POST", api.path("/bulk_archive"), true),
        ("POST", api.path("/bulk_delete"), true),
        ("POST", api.path(&format!("{one}/test_evaluation")), false),
        ("GET", api.path("/evaluation_reasons?distinct_id=x"), false),
        ("POST", api.path("/user_blast_radius"), false),
        ("GET", schedule.clone(), false),
        ("POST", schedule.clone(), true),
        ("GET", format!("{schedule}/1"), false),
        ("PATCH", format!("{schedule}/1"), true),
        ("DELETE", format!("{schedule}/1"), true),
    ];
    let foreign = format!("Test {}", api.foreign.id);
    let readonly = format!("Test {} member readonly", api.team.id);
    for (method, path, writes) in &endpoints {
        assert_eq!(
            api.send(None, method, path, &body).await.0,
            401,
            "{method} {path}"
        );
        assert_eq!(
            api.send(Some(&foreign), method, path, &body).await.0,
            404,
            "{method} {path}"
        );
        let (status, _) = api.send(Some(&readonly), method, path, &body).await;
        match writes {
            true => assert_eq!(status, 403, "{method} {path}"),
            false => assert!(matches!(status, 200 | 404), "{method} {path}: {status}"),
        }
    }
    // An id of another team is not found in the own one.
    for (method, rest) in [
        ("GET", ""),
        ("PATCH", ""),
        ("GET", "/activity"),
        ("GET", "/dependent_flags"),
        ("GET", "/related_insights"),
        ("POST", "/restore_version"),
        ("POST", "/copy"),
        ("POST", "/test_evaluation"),
    ] {
        let path = format!("/api/projects/{}/feature_flags/{id}{rest}", api.foreign.id);
        let (status, _) = api.send(Some(&foreign), method, &path, &body).await;
        assert_eq!(status, 404, "{method} {rest}");
    }
    let schedule = format!("/api/projects/{}/scheduled_changes", api.foreign.id);
    let (status, _) = api.send(Some(&foreign), "POST", &schedule, &body).await;
    assert_eq!(status, 400, "a change of a flag that is not theirs");
    assert_eq!(api.get(&one).await["version"], 1);
}

#[tokio::test]
async fn list() {
    let api = Api::start().await;
    for (key, more) in [
        ("my-first-flag", json!({"tags": ["x"]})),
        (
            "second",
            json!({"name": "My First", "active": false, "evaluation_runtime": "server"}),
        ),
        ("third", json!({"active": false, "archived": true})),
        (
            "fourth",
            json!({"filters": {
            "groups": [{"rollout_percentage": 5}],
            "multivariate": {"variants": [{"key": "a", "rollout_percentage": 100}]}}}),
        ),
        (
            "fifth",
            json!({"is_remote_configuration": true, "filters": {"payloads": {"true": "1"}}}),
        ),
    ] {
        let mut flag = json!({"key": key, "filters": everybody()});
        flag.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        api.create(flag).await;
    }
    sqlx::query(
        "UPDATE feature_flags SET created_at = now() - interval '40 days' WHERE team_id = $1",
    )
    .bind(api.team.id)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let ids = api.get("?order=key").await["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flag| flag["id"].to_string())
        .collect::<Vec<_>>();
    for (query, expected) in [
        ("?order=key".to_owned(), "fifth fourth my-first-flag second"),
        (
            "?order=-key&limit=2&offset=1".to_owned(),
            "my-first-flag fourth",
        ),
        (
            "?search=MY_FIRST&order=key".to_owned(),
            "my-first-flag second",
        ),
        ("?search=.*".to_owned(), ""),
        ("?active=false".to_owned(), "second"),
        ("?archived=true".to_owned(), "third"),
        ("?type=multivariant".to_owned(), "fourth"),
        (
            "?type=boolean&active=true&order=key".to_owned(),
            "fifth my-first-flag",
        ),
        ("?type=remote_config".to_owned(), "fifth"),
        ("?type=experiment".to_owned(), ""),
        ("?evaluation_runtime=server".to_owned(), "second"),
        (
            "?tags=[\"X\"]"
                .replace('"', "%22")
                .replace('[', "%5B")
                .replace(']', "%5D"),
            "my-first-flag",
        ),
        (
            "?order=key&excluded_tags=[\"x\"]"
                .replace('"', "%22")
                .replace('[', "%5B")
                .replace(']', "%5D"),
            "fifth fourth second",
        ),
        ("?key=SECOND".to_owned(), "second"),
        (
            "?created_by_id=1&order=key".to_owned(),
            "fifth fourth my-first-flag second",
        ),
        ("?created_by_id=2".to_owned(), ""),
        (
            format!("?ids={},{}&order=key", ids[0], ids[3]),
            "fifth second",
        ),
        ("?active=STALE&order=key".to_owned(), "fifth my-first-flag"),
    ] {
        let page = api.get(&query).await;
        let keys = page["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|flag| flag["key"].as_str().unwrap());
        assert_eq!(keys.collect::<Vec<_>>().join(" "), expected, "{query}");
        for flag in page["results"].as_array().unwrap() {
            let is_stale = matches!(flag["key"].as_str(), Some("fifth" | "my-first-flag"));
            let expected = match flag["archived"] == true {
                true => "ARCHIVED",
                false if is_stale => "STALE",
                false => "ACTIVE",
            };
            assert_eq!(flag["status"], expected, "{}", flag["key"]);
        }
    }
    let page = api.get("?order=key&limit=1&offset=1&search=f").await;
    assert_eq!(page["count"], 4);
    let base = format!("http://localhost:8000{}", api.path(""));
    assert_eq!(
        page["next"],
        format!("{base}?order=key&search=f&limit=1&offset=2")
    );
    assert_eq!(
        page["previous"],
        format!("{base}?order=key&search=f&limit=1")
    );
}

#[tokio::test]
async fn dependencies() {
    let api = Api::start().await;
    let a = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let b = api.create(json!({"key": "b", "filters": needs(&a)})).await;
    let c = api.create(json!({"key": "c", "filters": needs(&b)})).await;
    let on = api.evaluate(&api.team, "x").await;
    assert_eq!(on["c"]["enabled"], true);
    let path = |flag: &Value| format!("/{}", flag["id"]);

    let text = api
        .refused("PATCH", &path(&a), json!({"filters": needs(&c)}))
        .await;
    assert_eq!(text, "Circular dependency detected: a → c → b → a");
    let text = api
        .refused("PATCH", &path(&a), json!({"filters": needs(&a)}))
        .await;
    assert_eq!(text, "Feature flag 'a' cannot depend on itself");
    for (change, action) in [
        (json!({"active": false}), "disable"),
        (json!({"deleted": true}), "delete"),
    ] {
        let text = api.refused("PATCH", &path(&a), change).await;
        let expected = format!(
            "Cannot {action} this feature flag because other flags depend on it: b (ID: {}). \
             Please update or disable the dependent flags first.",
            b["id"]
        );
        assert_eq!(text, expected);
    }
    let text = api
        .refused("PATCH", &path(&a), json!({"evaluation_runtime": "client"}))
        .await;
    assert!(text.starts_with("Cannot make this flag evaluate client-side only because 1 flag(s)"));

    for flag in [&c, &b, &a] {
        api.patch(&flag["id"], json!({"active": false})).await;
    }
    let text = api
        .refused("PATCH", &path(&b), json!({"active": true}))
        .await;
    let expected = format!(
        "Cannot enable this feature flag because it depends on disabled flags: a (ID: {}). Please \
         enable the dependency flags first.",
        a["id"]
    );
    assert_eq!(text, expected);
    let text = api
        .refused("POST", "", json!({"key": "d", "filters": needs(&a)}))
        .await;
    assert!(text.starts_with("Cannot create dependency on disabled flag 'a'"));
}

/// Two changes that are fine alone but not together. One has to fail.
#[tokio::test]
async fn parallel_changes() {
    let api = Api::start().await;
    let a = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let b = api
        .create(json!({"key": "b", "filters": everybody()}))
        .await;
    let (path_a, path_b) = (format!("/{}", a["id"]), format!("/{}", b["id"]));
    let (first, second) = tokio::join!(
        api.call("PATCH", &path_a, json!({"filters": needs(&b)})),
        api.call("PATCH", &path_b, json!({"filters": needs(&a)})),
    );
    let mut statuses = [first.0, second.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 400], "no circle");

    let new = json!({"key": "same", "filters": everybody()});
    let results =
        futures::future::join_all((0..5).map(|_| api.call("POST", "", new.clone()))).await;
    assert_eq!(
        results.iter().filter(|(status, _)| *status == 201).count(),
        1
    );

    // An edit of an old version does not undo what somebody else changed.
    let old = api
        .create(json!({"key": "old", "name": "x", "filters": everybody()}))
        .await;
    let id = &old["id"];
    let base = json!({"version": 1, "original_flag": old, "name": "x", "active": true});
    let with = |more: Value| {
        let mut change = base.clone();
        change
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        change
    };
    api.patch(id, json!({"name": "y"})).await;
    let merged = api.patch(id, with(json!({"active": false}))).await;
    assert_eq!(
        (&merged["name"], &merged["active"]),
        (&json!("y"), &json!(false))
    );
    let (status, body) = api
        .call("PATCH", &format!("/{id}"), with(json!({"name": "z"})))
        .await;
    assert_eq!((status, &body["code"]), (409, &json!("conflict")));
}

#[tokio::test]
async fn cohorts() {
    let api = Api::start().await;
    let event = json!({"key": "$pageview", "type": "behavioral", "value": "performed_event"});
    let behavioral = json!({"properties": {"type": "OR", "values": [
        {"type": "AND", "values": [event]}]}});
    let behavioral = api.cohort(&api.team, "Active", false, behavioral).await;
    let nested = json!({"properties": {"type": "OR", "values": [
        {"key": "id", "type": "cohort", "value": behavioral}]}});
    let nested = api.cohort(&api.team, "Nested", false, nested).await;
    let foreign = api.cohort(&api.foreign, "Foreign", true, json!({})).await;
    let good = api.cohort(&api.team, "Good", true, json!({})).await;
    let filters =
        |id: i64| when(json!({"key": "id", "type": "cohort", "value": id, "operator": "in"}));
    for (id, expected) in [
        (
            behavioral,
            "Cohort 'Active' has an event-based condition and cannot be used in feature flags.",
        ),
        (
            nested,
            "Cohort 'Active' has an event-based condition and cannot be used in feature flags.",
        ),
        (foreign, &format!("Cohort with id {foreign} does not exist")),
    ] {
        let text = api
            .refused("POST", "", json!({"key": "a", "filters": filters(id)}))
            .await;
        assert_eq!(text, expected);
    }
    let flag = api
        .create(json!({"key": "a", "filters": filters(good)}))
        .await;

    // In another project the cohort is found by its name.
    let copy = format!("/{}/copy", flag["id"]);
    let target = json!({"target_project_ids": [api.second.id]});
    let (_, result) = api.call("POST", &copy, target.clone()).await;
    let text = &result["failed"][0]["error_message"];
    assert_eq!(
        text,
        "The project has no cohort 'Good'. Create it there first."
    );
    let there = api.cohort(&api.second, "Good", true, json!({})).await;
    let (status, result) = api.call("POST", &copy, target).await;
    assert_eq!(status, 200);
    let path = format!(
        "/api/projects/{}/feature_flags/{}",
        api.second.id, result["success"][0]["id"]
    );
    let (_, copied) = api.send(Some(&api.auth()), "GET", &path, "").await;
    assert_eq!(
        copied["filters"]["groups"][0]["properties"][0]["value"],
        there
    );
}

#[tokio::test]
async fn copy() {
    let api = Api::start().await;
    let first = api
        .create(json!({"key": "first", "filters": everybody()}))
        .await;
    let mut filters = needs(&first);
    filters["multivariate"] = json!({"variants": [{"key": "v", "rollout_percentage": 100}]});
    let flag = api
        .create(json!({"key": "copied", "name": "N", "filters": filters}))
        .await;
    let path = format!("/{}/copy", flag["id"]);
    let targets = json!({"target_project_ids": [api.second.id, api.foreign.id, api.team.id]});

    // The target has no flag `first`, so the copy would be on for everybody.
    let (status, result) = api.call("POST", &path, targets.clone()).await;
    assert_eq!(status, 200, "{result}");
    let copied = &result["success"][0];
    assert_eq!(
        (&copied["active"], &copied["updated_existing"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(
        copied["flag_dependency_warnings"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        result["failed"][0],
        json!({"project_id": api.foreign.id,
                                           "error_message": "Project not found."})
    );
    assert_eq!(result["failed"][1]["project_id"], json!(api.team.id));

    let (_, result) = api
        .call("POST", &format!("/{}/copy", first["id"]), targets.clone())
        .await;
    let first_there = &result["success"][0]["id"];
    let (_, result) = api.call("POST", &path, targets.clone()).await;
    let copied = &result["success"][0];
    assert_eq!(
        (&copied["active"], &copied["updated_existing"]),
        (&json!(true), &json!(true))
    );
    let there = format!(
        "/api/projects/{}/feature_flags/{}",
        api.second.id, copied["id"]
    );
    let (_, there) = api.send(Some(&api.auth()), "GET", &there, "").await;
    assert_eq!(
        there["filters"]["groups"][0]["properties"][0]["key"],
        first_there.to_string()
    );
    assert_eq!(there["name"], "N");
    assert_eq!(
        api.evaluate(&api.second, "x").await["copied"]["variant"],
        "v"
    );

    // Nothing of the old copy is left.
    api.patch(&flag["id"], json!({"filters": {"multivariate": null}}))
        .await;
    let (_, result) = api
        .call(
            "POST",
            &path,
            json!({"target_project_ids": [api.second.id],
                                                     "disable_copied_flag": true}),
        )
        .await;
    assert_eq!(result["success"][0]["active"], false);
    let path_there = format!(
        "/api/projects/{}/feature_flags/{}",
        api.second.id, there["id"]
    );
    let (_, there) = api.send(Some(&api.auth()), "GET", &path_there, "").await;
    assert_eq!(there["filters"]["multivariate"], Value::Null);
    api.refused("POST", &path, json!({"target_project_ids": []}))
        .await;
}

#[tokio::test]
async fn encrypted_payloads() {
    let api = Api::start().await;
    let hidden = "\"********* (encrypted)\"";
    let flag = api
        .create(json!({
            "key": "config", "is_remote_configuration": true, "has_encrypted_payloads": true,
            "filters": {"payloads": {"true": {"secret": 1}}},
        }))
        .await;
    assert_eq!(flag["filters"]["payloads"]["true"], hidden);
    assert_eq!(flag["filters"]["groups"][0]["rollout_percentage"], 100);
    let id = &flag["id"];
    let stored = async || -> String {
        sqlx::query_scalar(
            "SELECT filters -> 'payloads' ->> 'true' FROM feature_flags WHERE id = $1",
        )
        .bind(id.as_i64())
        .fetch_one(&api.context.postgres)
        .await
        .unwrap()
    };
    let sealed = stored().await;
    let open = |text: &str| api.context.secrets.open_text("flag_payload", text).unwrap();
    assert_eq!(open(&sealed), "{\"secret\":1}");

    // Other changes, and what stands for the payload, keep it.
    api.patch(id, json!({"name": "x"})).await;
    api.patch(
        id,
        json!({"filters": {"groups": [{"rollout_percentage": 50}]}}),
    )
    .await;
    api.patch(id, json!({"filters": flag["filters"]})).await;
    assert_eq!(stored().await, sealed);
    api.patch(id, json!({"filters": {"payloads": {"true": "2"}}}))
        .await;
    assert_eq!(open(&stored().await), "2");
    api.refused(
        "PATCH",
        &format!("/{id}"),
        json!({"has_encrypted_payloads": false}),
    )
    .await;

    let secret = format!("Test {}", api.team.id);
    let read = format!(
        "/api/projects/@current/feature_flags/config/remote_config?token={}",
        api.team.api_token
    );
    let (status, value) = api.send(Some(&secret), "GET", &read, "").await;
    assert_eq!((status, value), (200, json!("2")), "for a personal key");
    let activity = api
        .get(&format!("/{id}/activity?limit=100"))
        .await
        .to_string();
    assert!(!activity.contains("secret") && !activity.contains("enc1:"));

    let path = format!("/{id}/copy");
    let (_, result) = api
        .call(
            "POST",
            &path,
            json!({"target_project_ids": [api.second.id]}),
        )
        .await;
    assert_eq!(result["failed"], json!([]));
    let there = result["success"][0]["id"].as_i64().unwrap();
    let there: String = sqlx::query_scalar(
        "SELECT filters -> 'payloads' ->> 'true' FROM feature_flags WHERE id = $1",
    )
    .bind(there)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    assert_eq!(open(&there), "2");
    // A payload that becomes encrypted.
    let plain = api
        .create(json!({"key": "plain", "is_remote_configuration": true,
                                  "filters": {"payloads": {"true": "3"}}}))
        .await;
    let sealed = api
        .patch(&plain["id"], json!({"has_encrypted_payloads": true}))
        .await;
    assert_eq!(sealed["filters"]["payloads"]["true"], hidden);
}

#[tokio::test]
async fn counts_and_tests() {
    let api = Api::start().await;
    let cohort = api.cohort(&api.team, "Some", true, json!({})).await;
    for number in 0..20 {
        let plan = if number < 5 { "pro" } else { "free" };
        let uuid = api
            .person(&format!("p{number}"), json!({"plan": plan, "secret": 1}))
            .await;
        if number % 2 == 0 {
            sqlx::query("INSERT INTO static_cohort_members VALUES ($1, $2, $3)")
                .bind(cohort)
                .bind(api.team.id)
                .bind(uuid)
                .execute(&api.context.postgres)
                .await
                .unwrap();
        }
    }
    let pro = json!({"key": "plan", "type": "person", "value": "pro", "operator": "exact"});
    let member = json!({"key": "id", "type": "cohort", "value": cohort});
    for (properties, affected) in [
        (json!([]), 20),
        (json!([pro]), 5),
        (json!([pro, member]), 3),
        (
            json!([{"key": "plan", "type": "person", "operator": "is_not_set"}]),
            0,
        ),
        (
            json!([{"key": "1", "type": "flag", "value": true, "operator": "flag_evaluates_to"}]),
            20,
        ),
    ] {
        let body = json!({"condition": {"properties": properties, "rollout_percentage": 1}});
        let (status, result) = api.call("POST", "/user_blast_radius", body).await;
        assert_eq!(
            (status, result),
            (200, json!({"affected": affected, "total": 20}))
        );
    }
    sqlx::query(
        "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, 0, 'company')",
    )
    .bind(api.team.project_id)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    for (key, size) in [("a", 1), ("b", 50)] {
        sqlx::query(
            "INSERT INTO groups (team_id, type_index, group_key, properties, created_at) \
                     VALUES ($1, 0, $2, $3, now())",
        )
        .bind(api.team.id)
        .bind(key)
        .bind(json!({"size": size}))
        .execute(&api.context.postgres)
        .await
        .unwrap();
    }
    let big = json!({"key": "size", "type": "group", "group_type_index": 0, "operator": "gt", "value": 10});
    let body = json!({"condition": {"properties": [big]}, "group_type_index": 0});
    let (_, result) = api.call("POST", "/user_blast_radius", body).await;
    assert_eq!(result, json!({"affected": 1, "total": 2}));
    let text = api.refused("POST", "/user_blast_radius", json!({})).await;
    assert_eq!(text, "Missing condition for which to get blast radius");
    api.refused(
        "POST",
        "/user_blast_radius",
        json!({"condition": {"properties": [{"key": "a", "type": "event"}]}}),
    )
    .await;

    let mut filters = when(pro);
    filters["payloads"] = json!({"true": "7"});
    let flag = api
        .create(json!({"key": "for-pro", "filters": filters}))
        .await;
    let test = format!("/{}/test_evaluation", flag["id"]);
    let (_, result) = api.call("POST", &test, json!({"distinct_id": "p1"})).await;
    assert_eq!(
        result,
        json!({
            "flag_key": "for-pro", "result": true, "reason": "condition_match",
            "reason_description": "Matched condition set 1", "condition_index": 0, "payload": "7",
            "person_properties": {"plan": "pro"}, "evaluation_distinct_id": "p1",
            "conditions": [{"index": 0, "reason": "condition_match", "matches": [true],
                "condition": flag["filters"]["groups"][0]}],
        })
    );
    let (_, result) = api
        .call("POST", &test, json!({"distinct_id": "nobody"}))
        .await;
    assert_eq!(
        (&result["result"], &result["reason"]),
        (&json!(false), &json!("no_condition_match"))
    );
    let (status, _) = api
        .call("POST", &test, json!({"person_id": uuid::Uuid::nil()}))
        .await;
    assert_eq!(status, 404);
    api.refused("POST", &test, json!({})).await;
    let reasons = api.get("/evaluation_reasons?distinct_id=p1").await;
    assert_eq!(
        reasons,
        json!({"for-pro": {"value": true, "evaluation": {
        "reason": "condition_match", "condition_index": 0,
        "description": "Matched condition set 1"}}})
    );
    api.patch(&flag["id"], json!({"active": false})).await;
    let (_, result) = api.call("POST", &test, json!({"distinct_id": "p1"})).await;
    assert_eq!(result["reason"], "flag_not_found");
    assert_eq!(
        api.get("/evaluation_reasons?distinct_id=p1").await,
        json!({})
    );
}

#[tokio::test]
async fn scheduled_changes() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "later", "filters": everybody()}))
        .await;
    let id = flag["id"].to_string();
    let base = format!("/api/projects/{}/scheduled_changes", api.team.id);
    let auth = api.auth();
    let call = async |method: &str, rest: &str, body: Value| {
        api.send(
            Some(&auth),
            method,
            &format!("{base}{rest}"),
            &body.to_string(),
        )
        .await
    };
    let plan = |time: &str, operation: &str, value: Value| {
        json!({"record_id": id, "model_name": "FeatureFlag", "scheduled_at": time,
               "payload": {"operation": operation, "value": value}})
    };
    let (past, future) = ("2020-01-01T00:00:00Z", "2100-01-01T00:00:00Z");
    let added = json!({"groups": [{"properties": [], "rollout_percentage": 5}]});
    let variants =
        json!({"variants": [{"key": "v", "rollout_percentage": 100}], "payloads": {"v": "1"}});
    for (time, operation, value) in [
        ("2020-01-01T00:00:03Z", "update_status", json!(false)),
        ("2020-01-01T00:00:02Z", "add_release_condition", added),
        (past, "update_variants", variants),
        (future, "update_status", json!(true)),
    ] {
        let (status, body) = call("POST", "", plan(time, operation, value)).await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["record_id"], id);
    }
    for invalid in [
        plan(past, "update_status", json!("no")),
        plan(past, "explode", json!(true)),
        plan(past, "add_release_condition", json!({"groups": []})),
        plan(
            past,
            "update_variants",
            json!({"variants": [{"key": "a", "rollout_percentage": 1}]}),
        ),
    ] {
        assert_eq!(call("POST", "", invalid.clone()).await.0, 400, "{invalid}");
    }

    // Two jobs together apply each change once.
    tokio::join!(api.apply_due(), api.apply_due());
    let flag = api.get(&format!("/{id}")).await;
    assert_eq!(flag["active"], false);
    assert_eq!(flag["filters"]["groups"].as_array().unwrap().len(), 2);
    assert_eq!(flag["filters"]["multivariate"]["variants"][0]["key"], "v");
    assert_eq!(flag["version"], 4);
    api.apply_due().await;
    assert_eq!(api.get(&format!("/{id}")).await["version"], 4);

    let (_, page) = call("GET", &format!("?record_id={id}"), Value::Null).await;
    assert_eq!(page["count"], 4);
    let last = &page["results"][3];
    assert_eq!(
        (&last["executed_at"], &last["scheduled_at"]),
        (&Value::Null, &json!(future))
    );
    let done = format!("/{}", page["results"][0]["id"]);
    assert_eq!(
        call("PATCH", &done, json!({"scheduled_at": future}))
            .await
            .0,
        400
    );
    let waiting = format!("/{}", last["id"]);
    let (status, changed) = call(
        "PATCH",
        &waiting,
        json!({"payload":
        {"operation": "add_release_condition", "value": {"groups": [{"variant": "gone"}]}},
        "scheduled_at": past}),
    )
    .await;
    assert_eq!((status, &changed["scheduled_at"]), (200, &json!(past)));
    api.apply_due().await;
    let (_, failed) = call("GET", &waiting, Value::Null).await;
    let reason = "groups[2].variant: Variant override 'gone' does not match any variant key.";
    assert_eq!(failed["failure_reason"], reason);
    assert_eq!(call("DELETE", &waiting, Value::Null).await.0, 204);
    assert_eq!(call("DELETE", &waiting, Value::Null).await.0, 404);
}

/// Documents from a migration that no flags server can read.
#[tokio::test]
async fn unreadable_filters() {
    let api = Api::start().await;
    api.create(json!({"key": "good", "filters": everybody()}))
        .await;
    let forms = [
        json!({"groups": null}),
        json!({"groups": [{"rollout_percentage": "100"}]}),
        json!({"groups": [], "multivariate": {}}),
        when(json!({"key": "plan", "value": "pro"})),
        json!([]),
    ];
    for (index, stored) in forms.iter().enumerate() {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(api.team.id)
        .bind(format!("old-{index}"))
        .bind(stored)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
        let id = json!(id);
        assert_eq!(&api.get(&format!("/{id}")).await["filters"], stored);

        // Other changes leave them as they are.
        let changed = api.patch(&id, json!({"name": "Renamed"})).await;
        assert_eq!(&changed["filters"], stored);
        for active in [false, true] {
            let changed = api.patch(&id, json!({"active": active})).await;
            assert_eq!(&changed["filters"], stored);
        }
        let kept: Value = sqlx::query_scalar("SELECT filters FROM feature_flags WHERE id = $1")
            .bind(id.as_i64())
            .fetch_one(&api.context.postgres)
            .await
            .unwrap();
        assert_eq!(&kept, stored);
    }
    assert_eq!(api.get("").await["count"], forms.len() + 1);

    let body = json!({"token": api.team.api_token, "distinct_id": "person"}).to_string();
    let (_, answer) = api.send(None, "POST", "/flags/?v=2", &body).await;
    let keys: Vec<_> = answer["flags"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["good"]);
    // So that SDKs keep the last value of the others.
    assert_eq!(answer["errorsWhileComputingFlags"], true);

    // JSON that serde cannot hold does not block the other flags.
    let deep = format!("{}{}", "[".repeat(140), "]".repeat(140));
    for (index, value) in ["1e400", &deep].into_iter().enumerate() {
        let stored = format!(r#"{{"groups": [{{"properties": [{{"value": {value}}}]}}]}}"#);
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3::jsonb) \
             RETURNING id",
        )
        .bind(api.team.id)
        .bind(format!("undecodable-{index}"))
        .bind(stored)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
        let id = json!(id);
        let list = api.get("").await;
        let flags = list["results"].as_array().unwrap();
        let shown = flags.iter().find(|flag| flag["id"] == id).unwrap();
        assert_eq!(
            (&shown["broken"], &shown["filters"]),
            (&json!(true), &Value::Null)
        );
        let good = flags.iter().find(|flag| flag["key"] == "good").unwrap();
        assert_eq!(good["broken"], false);
        api.create(json!({"key": format!("new-{index}"), "filters": everybody()}))
            .await;

        let stored = async || -> String {
            sqlx::query_scalar("SELECT filters::text FROM feature_flags WHERE id = $1")
                .bind(id.as_i64())
                .fetch_one(&api.context.postgres)
                .await
                .unwrap()
        };
        let before = stored().await;
        let disabled = api.patch(&id, json!({"active": false})).await;
        assert_eq!(disabled["active"], false);
        assert_eq!(stored().await, before, "nothing is lost by that");
        let replaced = json!({"active": true, "filters": everybody()});
        assert_eq!(api.patch(&id, replaced).await["broken"], false);
        assert_eq!(
            api.evaluate_key(&format!("undecodable-{index}")).await,
            true
        );
    }
}

/// Our server sees nobody in such a cohort, as PostHog's. SDKs that evaluate flags
/// themselves are given the conditions, as PostHog gives them.
#[tokio::test]
async fn cohorts_from_legacy_groups() {
    let api = Api::start().await;
    let properties = json!({"type": "OR", "values": [
        {"key": "plan", "type": "person", "value": "pro", "operator": "exact"}]});
    let filters = json!({"from_legacy_groups": true, "properties": properties});
    let id = api.cohort(&api.team, "Old", false, filters).await;
    let member = when(json!({"key": "id", "type": "cohort", "value": id, "operator": "in"}));
    api.create(json!({"key": "a", "filters": member})).await;
    api.person("person", json!({"plan": "pro"})).await;
    let flags = api.evaluate(&api.team, "person").await;
    assert_eq!(flags["a"]["enabled"], false);

    let rows = app_flags::store::load(&api.context, &api.team)
        .await
        .unwrap();
    let local = app_flags::local::build(&api.team, rows);
    let local: Value = serde_json::from_slice(&local.body).unwrap();
    assert_eq!(local["cohorts"], json!({id.to_string(): properties}));
    assert_eq!(local["flags"][0]["key"], "a");
}

const PAST: &str = "2020-01-01T00:00:00Z";
const FUTURE: &str = "2100-01-01T00:00:00Z";

fn plan(flag: &Value, time: &str, operation: &str, value: Value) -> Value {
    json!({"record_id": flag["id"].to_string(), "model_name": "FeatureFlag",
           "scheduled_at": time, "payload": {"operation": operation, "value": value}})
}

/// A change that cannot be applied now does not hold up those of other flags and teams.
#[tokio::test]
async fn a_failing_scheduled_change_does_not_stop_others() {
    let api = Api::start().await;
    // Nobody finds this team, so its change fails until somebody does. It is due first.
    let unknown = testing::new_team(&api.context).await;
    let waiting: i64 = sqlx::query_scalar(
        "WITH f AS (INSERT INTO feature_flags (team_id, key) VALUES ($1, 'x') RETURNING id) \
         INSERT INTO scheduled_flag_changes (flag_id, change, run_at) \
         SELECT id, '{\"operation\": \"update_status\", \"value\": false}', '1999-01-01' FROM f \
         RETURNING id",
    )
    .bind(unknown.id)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    let flag = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let change = plan(&flag, PAST, "update_status", json!(false));
    assert_eq!(api.schedule("POST", "", change).await.0, 201);
    api.apply_due().await;
    let flag = api.get(&format!("/{}", flag["id"])).await;
    assert_eq!(flag["active"], false);
    let state = "SELECT executed_at IS NULL AND last_error IS NULL \
                 FROM scheduled_flag_changes WHERE id = $1";
    let still_due: bool = sqlx::query_scalar(state)
        .bind(waiting)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert!(still_due, "it is tried again");
}

#[tokio::test]
async fn a_scheduled_change_of_a_deleted_flag() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let change = plan(&flag, PAST, "update_status", json!(false));
    let (_, change) = api.schedule("POST", "", change).await;
    api.patch(&flag["id"], json!({"deleted": true})).await;
    api.apply_due().await;
    let (_, change) = api
        .schedule("GET", &format!("/{}", change["id"]), Value::Null)
        .await;
    assert_eq!(change["failure_reason"], "Feature flag not found.");
    let flag = api.get(&format!("/{}", flag["id"])).await;
    assert_eq!(
        (&flag["active"], &flag["version"]),
        (&json!(true), &json!(2))
    );
}

#[tokio::test]
async fn scheduled_payloads_are_secret() {
    let api = Api::start().await;
    let hidden = "\"********* (encrypted)\"";
    let flag = api
        .create(json!({
            "key": "config", "is_remote_configuration": true, "has_encrypted_payloads": true,
            "filters": {"payloads": {"true": "1"}},
        }))
        .await;
    let value = |first: &str, second: &str| {
        json!({"variants": [{"key": "a", "rollout_percentage": 50},
                            {"key": "b", "rollout_percentage": 50}],
               "payloads": {"a": first, "b": second}})
    };
    let plan = |flag: &Value, value: Value| plan(flag, FUTURE, "update_variants", value);
    let secret = value("\"swordfish\"", "\"mackerel\"");
    let (status, change) = api.schedule("POST", "", plan(&flag, secret.clone())).await;
    assert_eq!(status, 201, "{change}");
    let shown = value(hidden, hidden);
    assert_eq!(change["payload"]["value"], shown);
    let one = format!("/{}", change["id"]);
    assert_eq!(
        api.schedule("GET", &one, Value::Null).await.1["payload"]["value"],
        shown
    );
    let list = api.schedule("GET", "", Value::Null).await.1;
    assert_eq!(list["results"][0]["payload"]["value"], shown);
    let stored = async || -> String {
        sqlx::query_scalar("SELECT change::text FROM scheduled_flag_changes WHERE id = $1")
            .bind(change["id"].as_i64())
            .fetch_one(&api.context.postgres)
            .await
            .unwrap()
    };
    let text = stored().await;
    assert!(
        !text.contains("swordfish") && !text.contains("mackerel"),
        "{text}"
    );

    // What is sent back as it was shown stays.
    let edit = json!({"payload": {"operation": "update_variants",
                                  "value": value(hidden, "\"trout\"")}, "scheduled_at": PAST});
    let (status, changed) = api.schedule("PATCH", &one, edit).await;
    assert_eq!((status, &changed["payload"]["value"]), (200, &shown));
    assert!(!stored().await.contains("trout"));
    api.apply_due().await;
    let read = async || -> Value {
        sqlx::query_scalar("SELECT filters -> 'payloads' FROM feature_flags WHERE id = $1")
            .bind(flag["id"].as_i64())
            .fetch_one(&api.context.postgres)
            .await
            .unwrap()
    };
    let payloads = read().await;
    let open = |key: &str| {
        let sealed = payloads[key].as_str().unwrap();
        api.context
            .secrets
            .open_text("flag_payload", sealed)
            .unwrap()
    };
    assert_eq!(
        (open("a"), open("b")),
        ("\"swordfish\"".into(), "\"trout\"".into())
    );

    // Secrets do not get into a flag whose payloads everybody sees by then.
    let (_, late) = api.schedule("POST", "", plan(&flag, secret)).await;
    let late = format!("/{}", late["id"]);
    let open = json!({"has_encrypted_payloads": false,
                      "filters": {"payloads": {"a": "1", "b": "2"}}});
    api.patch(&flag["id"], open).await;
    assert_eq!(
        api.schedule("GET", &late, Value::Null).await.1["payload"]["value"],
        shown
    );
    api.schedule("PATCH", &late, json!({"scheduled_at": PAST}))
        .await;
    api.apply_due().await;
    let (_, late) = api.schedule("GET", &late, Value::Null).await;
    assert!(
        late["failure_reason"].as_str().unwrap().contains("secret"),
        "{late}"
    );
    assert_eq!(read().await, json!({"a": "1", "b": "2"}));

    // A new payload of a change that has secrets is secret too.
    let third = json!({
        "key": "third", "is_remote_configuration": true, "has_encrypted_payloads": true});
    let flag = api.create(third).await;
    let (_, change) = api
        .schedule("POST", "", plan(&flag, value("\"salmon\"", "2")))
        .await;
    api.patch(&flag["id"], json!({"has_encrypted_payloads": false}))
        .await;
    let one = format!("/{}", change["id"]);
    let edit = json!({"payload": {"operation": "update_variants",
                                  "value": value("\"herring\"", hidden)}});
    let (status, edited) = api.schedule("PATCH", &one, edit).await;
    assert_eq!((status, &edited["payload"]["value"]), (200, &shown));
    let read = api.schedule("GET", &one, Value::Null).await.1;
    assert_eq!(read["payload"]["value"], shown);

    // Payloads that are not secret are shown, until the flag's are.
    let plain = api
        .create(json!({"key": "plain", "is_remote_configuration": true}))
        .await;
    let visible = value("1", "2");
    let (_, change) = api
        .schedule("POST", "", plan(&plain, visible.clone()))
        .await;
    assert_eq!(change["payload"]["value"], visible);
    api.patch(&plain["id"], json!({"has_encrypted_payloads": true}))
        .await;
    let one = format!("/{}", change["id"]);
    assert_eq!(
        api.schedule("GET", &one, Value::Null).await.1["payload"]["value"],
        shown
    );
}

#[tokio::test]
async fn reserved_variant_names() {
    let api = Api::start().await;
    let named = |key: &str| {
        json!({"groups": [{}], "multivariate": {"variants": [
            {"key": key, "rollout_percentage": 100}]}})
    };
    let expected = "The variant key \"false\" is reserved. Choose another key.";
    let new = json!({"key": "a", "filters": named("false")});
    assert_eq!(api.refused("POST", "", new).await, expected);
    let flag = api.create(json!({"key": "a", "filters": named("x")})).await;
    let path = format!("/{}", flag["id"]);
    let change = json!({"filters": named("false")});
    assert_eq!(api.refused("PATCH", &path, change.clone()).await, expected);
    let later = named("false")["multivariate"].clone();
    let later = plan(&flag, FUTURE, "update_variants", later);
    let (status, body) = api.schedule("POST", "", later).await;
    assert_eq!((status, &body["detail"]), (400, &json!(expected)));

    // An imported flag that has the name can be saved with it, but not `$false`.
    for (stored, status) in [("false", 200), ("", 200), ("$false", 400)] {
        sqlx::query("UPDATE feature_flags SET filters = $2 WHERE id = $1")
            .bind(flag["id"].as_i64())
            .bind(named(stored))
            .execute(&api.context.postgres)
            .await
            .unwrap();
        let change = json!({"filters": named(stored)});
        assert_eq!(
            api.call("PATCH", &path, change).await.0,
            status,
            "{stored:?}"
        );
        let conditions = json!({"filters": {"groups": [{"rollout_percentage": 1}]}});
        api.patch(&flag["id"], conditions).await;
    }
}

/// Lets the caller only read one of the teams.
struct ReadOnly {
    inner: std::sync::Arc<dyn Authorizer>,
    team: TeamId,
}

#[async_trait]
impl Authorizer for ReadOnly {
    async fn team(
        &self,
        headers: &HeaderMap,
        team: TeamId,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        match team == self.team && scope.write {
            true => Err(ApiError::Forbidden),
            false => self.inner.team(headers, team, scope).await,
        }
    }

    async fn project(
        &self,
        headers: &HeaderMap,
        project: ProjectId,
        scope: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        self.inner.project(headers, project, scope).await
    }

    async fn instance_admin(&self, headers: &HeaderMap, write: bool) -> Result<UserId, ApiError> {
        self.inner.instance_admin(headers, write).await
    }

    async fn sdk(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        scope: Scope,
    ) -> Result<TeamAccess, ApiError> {
        self.inner.sdk(headers, token, scope).await
    }
}

#[tokio::test]
async fn copying_needs_the_right_to_write_in_the_target() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    let auth = ReadOnly {
        inner: std::sync::Arc::clone(&api.context.auth),
        team: api.second.id,
    };
    let context = Context {
        auth: std::sync::Arc::new(auth),
        ..api.context.clone()
    };
    let router = app_flags::routes().split_for_parts().0;
    let api = Api {
        router: router.with_state(context),
        ..api
    };
    let there = format!("/api/projects/{}/feature_flags", api.second.id);
    let (status, _) = api.send(Some(&api.auth()), "GET", &there, "").await;
    assert_eq!(status, 200);
    let target = json!({"target_project_ids": [api.second.id]});
    let (_, result) = api
        .call("POST", &format!("/{}/copy", flag["id"]), target)
        .await;
    assert_eq!(result["success"], json!([]));
    assert_eq!(result["failed"][0]["error_message"], "Project not found.");
}

/// The patterns of a team have to fit into memory together.
#[tokio::test]
async fn patterns_that_no_longer_fit_are_refused() {
    let api = Api::start().await;
    // Look-behinds of varying length are cheap to compile for their size.
    let property = |key: &str, count: usize| {
        json!({"key": "a", "type": "person", "operator": "regex",
               "value": format!("(?<=x{{0,{count}}}){key}")})
    };
    let pattern = |key: &str, count: usize| when(property(key, count));
    for index in 0..2 {
        // Of two filters with the same text, only one would count.
        let properties = ["a", "b", "c"].map(|key| property(&format!("{key}{index}"), 20_000));
        let large = json!({"groups": [{"properties": properties}]});
        sqlx::query("INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, $2, $3)")
            .bind(api.team.id)
            .bind(format!("large-{index}"))
            .bind(large)
            .execute(&api.context.postgres)
            .await
            .unwrap();
    }
    let flag = |key: &str, count: usize, active: bool| json!({"key": key, "filters": pattern(key, count), "active": active});
    let reason = "need too much memory";
    let refused = api.refused("POST", "", flag("new", 25_000, true)).await;
    assert!(refused.contains(reason), "{refused}");
    // A disabled flag takes no memory, until somebody enables it.
    let disabled = api.create(flag("later", 25_000, false)).await;
    let path = format!("/{}", disabled["id"]);
    api.patch(&disabled["id"], json!({"name": "still disabled"}))
        .await;
    let refused = api.refused("PATCH", &path, json!({"active": true})).await;
    assert!(refused.contains(reason), "{refused}");
    let small = api.create(flag("small", 100, true)).await;
    // All that was accepted has an answer.
    api.evaluate(&api.team, "user").await;
    let grown = json!({"filters": pattern("small", 25_000)});
    let path = format!("/{}", small["id"]);
    let refused = api.refused("PATCH", &path, grown.clone()).await;
    assert!(refused.contains(reason), "{refused}");

    sqlx::query("UPDATE feature_flags SET active = false WHERE team_id = $1 AND key = 'large-0'")
        .bind(api.team.id)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    app_flags::store::store().changed(api.team.id);
    api.patch(&small["id"], grown).await;
}

#[tokio::test]
async fn early_access_features() {
    let api = Api::start().await;
    let root = format!("/api/projects/{}/early_access_feature", api.team.id);
    let call = async |method: &str, rest: &str, body: Value| {
        let path = format!("{root}{rest}");
        api.send(Some(&api.auth()), method, &path, &body.to_string())
            .await
    };
    let sdk = async |query: &str| {
        let token = &api.team.api_token;
        let path = format!("/api/early_access_features/?token={token}{query}");
        api.send(None, "GET", &path, "").await.1["earlyAccessFeatures"].clone()
    };
    let new = json!({"name": "New dashboard", "stage": "concept", "payload": {"a": 1},
        "documentation_url": "https://example.com/docs"});
    let (status, feature) = call("POST", "/", new.clone()).await;
    assert_eq!(status, 201, "{feature}");
    let (id, flag) = (feature["id"].as_str().unwrap(), &feature["feature_flag"]);
    assert_eq!(flag["key"], "new-dashboard");
    let (path, flag) = (format!("/{id}"), flag["id"].clone());

    // Who joins has it only from `alpha` on.
    let joined = json!({"$feature_enrollment/new-dashboard": true});
    api.person("joined", joined).await;
    api.person("other", json!({})).await;
    let has = async |person: &str| {
        let flags = api.evaluate(&api.team, person).await;
        flags["new-dashboard"]["enabled"] == true
    };
    assert!(!has("joined").await);
    assert_eq!(sdk("").await, json!([]));
    assert_eq!(sdk("&stage=beta&stage=concept").await[0]["id"], id);
    let (status, changed) = call("PATCH", &path, json!({"stage": "beta"})).await;
    assert_eq!((status, &changed["stage"]), (200, &json!("beta")));
    assert!(has("joined").await && !has("other").await);
    let shown = &sdk("").await[0];
    let expected = json!({"id": id, "name": "New dashboard", "description": "", "stage": "beta",
        "documentationUrl": "https://example.com/docs", "imageUrl": "",
        "flagKey": "new-dashboard", "payload": {"a": 1}, "assignee": null});
    assert_eq!(shown, &expected);

    // The flag shows it, and stays as long as the feature does.
    let shown = api.get(&format!("/{flag}")).await;
    assert_eq!(shown["features"][0]["id"], id);
    let detail = api
        .refused("PATCH", &format!("/{flag}"), json!({"deleted": true}))
        .await;
    assert!(detail.contains("early access"), "{detail}");

    let everybody = json!({"stage": "general-availability", "rollout_to_all": true});
    assert_eq!(call("PATCH", &path, everybody).await.0, 200);
    assert!(has("other").await);

    // Bad input.
    for (field, bad) in [
        ("name", json!({"name": " ", "stage": "beta"})),
        ("stage", json!({"name": "A", "stage": "gamma"})),
        ("stage", json!({"name": "A"})),
        ("name", json!({"name": "新", "stage": "beta"})),
        ("name", new.clone()),
        (
            "documentation_url",
            json!({"documentation_url": "javascript:alert(1)"}),
        ),
        (
            "feature_flag_id",
            json!({"name": "A", "stage": "beta", "feature_flag_id": flag}),
        ),
        (
            "feature_flag_id",
            json!({"name": "A", "stage": "beta", "feature_flag_id": 0}),
        ),
    ] {
        let (status, answer) = call("POST", "/", bad).await;
        assert_eq!((status, &answer["attr"]), (400, &json!(field)), "{answer}");
    }

    // Others do not get at it.
    let foreign = format!("/api/projects/{}/early_access_feature/{id}", api.second.id);
    for method in ["GET", "PATCH", "DELETE"] {
        let (status, _) = api.send(Some(&api.auth()), method, &foreign, "{}").await;
        assert_eq!(status, 404);
    }
    assert_eq!(api.send(None, "GET", &root, "").await.0, 401);

    // It is final.
    let (status, answer) = call("PATCH", &path, json!({"stage": "beta"})).await;
    assert_eq!((status, &answer["attr"]), (400, &json!("stage")));

    // Somebody of the project looks after it.
    let assignee = json!({"type": "user", "id": 1});
    let (_, changed) = call("PATCH", &path, json!({"assignee": assignee})).await;
    assert_eq!(changed["assignee"], assignee);
    let (_, changed) = call("PATCH", &path, json!({"payload": {"b": 2}})).await;
    assert_eq!(changed["assignee"], assignee, "absent, it stays");
    let nobody = json!({"assignee": {"type": "user", "id": 999_999_999}});
    let (status, answer) = call("PATCH", &path, nobody).await;
    assert_eq!((status, &answer["attr"]), (400, &json!("assignee")));
    let (_, changed) = call("PATCH", &path, json!({"assignee": null})).await;
    assert_eq!(changed["assignee"], Value::Null);

    assert_eq!(call("GET", "?search=DASH", Value::Null).await.1["count"], 1);
    assert_eq!(call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(call("GET", &path, Value::Null).await.0, 404);
    assert_eq!(sdk("&stage=general-availability").await, json!([]));

    // It can come back, as long as its flag is there.
    let back = format!("{path}/restore/");
    let (status, _) = api
        .send(
            Some(&api.auth()),
            "POST",
            &format!("{foreign}/restore/"),
            "",
        )
        .await;
    assert_eq!(status, 404);
    let (status, restored) = call("POST", &back, Value::Null).await;
    assert_eq!((status, &restored["id"]), (200, &json!(id)), "{restored}");
    assert_eq!(restored["payload"], json!({"b": 2}));
    assert_eq!(call("POST", &back, Value::Null).await.0, 404);
    assert_eq!(call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(
        api.patch(&flag, json!({"deleted": true})).await["deleted"],
        true
    );
    let (status, answer) = call("POST", &back, Value::Null).await;
    assert_eq!(status, 400, "{answer}");

    // Those who joined lose it and get it back.
    let (_, feature) = call("POST", "/", json!({"name": "Short cart", "stage": "beta"})).await;
    let path = format!("/{}", feature["id"].as_str().unwrap());
    api.person("early", json!({"$feature_enrollment/short-cart": true}))
        .await;
    let has = async || api.evaluate(&api.team, "early").await["short-cart"]["enabled"] == true;
    assert!(has().await);
    assert_eq!(call("DELETE", &path, Value::Null).await.0, 204);
    assert!(!has().await);
    let (status, _) = call("POST", &format!("{path}/restore/"), Value::Null).await;
    assert_eq!(status, 200);
    assert!(has().await);
}

#[tokio::test]
async fn repeated_changes() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "nightly", "active": false, "filters": everybody()}))
        .await;
    let plan = |more: Value| {
        let mut plan = json!({"record_id": flag["id"].to_string(), "model_name": "FeatureFlag",
            "scheduled_at": "2020-01-01T08:00:00Z", "is_recurring": true,
            "payload": {"operation": "update_status", "value": true}});
        for (name, value) in more.as_object().unwrap() {
            plan[name] = value.clone();
        }
        plan
    };
    let state = async |id: &Value| api.schedule("GET", &format!("/{id}"), Value::Null).await.1;
    let new = plan(json!({"recurrence_interval": "monthly"}));
    let (status, monthly) = api.schedule("POST", "", new).await;
    assert_eq!(status, 201, "{monthly}");
    let id = &monthly["id"];
    api.apply_due().await;
    let time = |change: &Value, field: &str| {
        let time = change[field].as_str().unwrap();
        time.parse::<chrono::DateTime<chrono::Utc>>().unwrap()
    };
    let after = state(id).await;
    let now = chrono::Utc::now();
    assert!(time(&after, "scheduled_at") > now, "{after}");
    assert!(time(&after, "scheduled_at") < now + chrono::TimeDelta::days(32));
    assert!(after["executed_at"].is_null() && after["last_executed_at"].is_string());
    let path = format!("/{}", flag["id"]);
    assert_eq!(api.get(&path).await["active"], true);
    assert_eq!(
        api.get(&path).await["version"],
        2,
        "missed times are left out"
    );

    // Paused, it stays, and does not hold up a later change of the flag.
    let edit = json!({"is_recurring": false, "scheduled_at": "2020-01-01T08:00:00Z"});
    let (status, paused) = api.schedule("PATCH", &format!("/{id}"), edit).await;
    assert_eq!(
        (status, &paused["recurrence_interval"]),
        (200, &json!("monthly"))
    );
    let once = plan(
        json!({"is_recurring": false, "scheduled_at": "2020-01-02T08:00:00Z",
        "payload": {"operation": "update_status", "value": false}}),
    );
    let (_, once) = api.schedule("POST", "", once).await;
    for _ in 0..50 {
        let jobs = app_flags::jobs();
        let stop = CancellationToken::new();
        jobs[0].run(&api.context, Value::Null, stop).await.unwrap();
        if state(&once["id"]).await["executed_at"].is_string() {
            break;
        }
    }
    assert!(state(&once["id"]).await["executed_at"].is_string());
    assert_eq!(api.get(&path).await["active"], false);
    assert_eq!(state(id).await["scheduled_at"], paused["scheduled_at"]);
    assert_eq!(
        api.schedule("DELETE", &format!("/{id}"), Value::Null)
            .await
            .0,
        204
    );

    // The end: before the first time, and before the next one.
    let soon = (now + chrono::TimeDelta::hours(1)).to_rfc3339();
    for (end, active) in [("2020-01-03T00:00:00Z", false), (soon.as_str(), true)] {
        let new = plan(json!({"cron_expression": "0 9 1 1 *", "end_date": end}));
        let (status, change) = api.schedule("POST", "", new).await;
        assert_eq!(
            (status, &change["timezone"]),
            (201, &json!(api.team.timezone))
        );
        api.apply_due().await;
        assert!(state(&change["id"]).await["executed_at"].is_string());
        assert_eq!(api.get(&path).await["active"], active);
    }

    for (field, bad) in [
        ("recurrence_interval", json!({})),
        (
            "recurrence_interval",
            json!({"recurrence_interval": "hourly"}),
        ),
        ("cron_expression", json!({"cron_expression": "0 0 0 * * *"})),
        (
            "cron_expression",
            json!({"cron_expression": "0 0 * * *", "recurrence_interval": "daily"}),
        ),
        (
            "is_recurring",
            json!({"is_recurring": false, "recurrence_interval": "daily"}),
        ),
        (
            "end_date",
            json!({"recurrence_interval": "daily", "end_date": "2019-01-01T00:00:00Z"}),
        ),
        (
            "payload",
            json!({"recurrence_interval": "daily", "payload": {
            "operation": "add_release_condition", "value": everybody()}}),
        ),
    ] {
        let (status, answer) = api.schedule("POST", "", plan(bad)).await;
        assert_eq!((status, &answer["attr"]), (400, &json!(field)), "{answer}");
    }
}

/// The history has old and new values, and an earlier version comes back.
#[tokio::test]
async fn versions() {
    let api = Api::start().await;
    let share = |share: i64| json!({"groups": [{"properties": [], "rollout_percentage": share}]});
    let flag = api
        .create(json!({"key": "steps", "name": "Old", "filters": share(10)}))
        .await;
    let id = &flag["id"];
    // As a flag that was changed last by a server that kept no versions.
    sqlx::query("DELETE FROM feature_flag_versions WHERE flag_id = $1")
        .bind(id.as_i64())
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let variants = json!([{"key": "a", "rollout_percentage": 100}]);
    let mut filters = share(50);
    filters["multivariate"] = json!({"variants": variants});
    filters["payloads"] = json!({"a": "1"});
    api.patch(id, json!({"name": "New", "filters": filters}))
        .await;
    let history = api.get(&format!("/{id}/activity")).await;
    let changes = history["results"][0]["detail"]["changes"]
        .as_array()
        .unwrap();
    let of = |field: &str| changes.iter().find(|one| one["field"] == field).unwrap();
    assert_eq!(
        (&of("name")["before"], &of("name")["after"]),
        (&json!("Old"), &json!("New"))
    );
    let shares = ["before", "after"]
        .map(|when| of("filters")[when]["groups"][0]["rollout_percentage"].as_f64());
    assert_eq!(shares, [Some(10.0), Some(50.0)]);
    let all = api.get("/activity").await;
    assert_eq!(all["results"][0], history["results"][0]);

    let restore = format!("/{id}/restore_version");
    let (status, back) = api.call("POST", &restore, json!({"version": 1})).await;
    assert_eq!(status, 200, "{back}");
    assert_eq!(back["filters"]["groups"], flag["filters"]["groups"]);
    assert!(back["filters"]["multivariate"].is_null() && back["filters"]["payloads"].is_null());
    assert_eq!(
        (&back["name"], &back["version"]),
        (&json!("New"), &json!(3))
    );
    let detail = api.refused("POST", &restore, json!({"version": 99})).await;
    assert!(detail.contains("gone"), "{detail}");

    // A payload that becomes secret is not in the past either.
    let config = api
        .create(json!({"key": "secret", "is_remote_configuration": true,
                       "filters": {"payloads": {"true": "\"hidden words\""}}}))
        .await;
    api.patch(&config["id"], json!({"has_encrypted_payloads": true}))
        .await;
    let kept: Vec<String> =
        sqlx::query_scalar("SELECT state::text FROM feature_flag_versions WHERE flag_id = $1")
            .bind(config["id"].as_i64())
            .fetch_all(&api.context.postgres)
            .await
            .unwrap();
    assert!(!kept.is_empty() && !kept.concat().contains("hidden words"));
}

#[tokio::test]
async fn changes_of_many() {
    let api = Api::start().await;
    let first = api
        .create(json!({"key": "a1", "filters": everybody(), "tags": ["old"]}))
        .await;
    let second = api
        .create(json!({"key": "a2", "filters": everybody()}))
        .await;
    let needing = api
        .create(json!({"key": "b", "filters": needs(&first)}))
        .await;
    let survey = api
        .create(json!({"key": "asked", "filters": everybody()}))
        .await;
    sqlx::query(
        "INSERT INTO surveys (id, team_id, name, linked_flag_id) \
         VALUES (gen_random_uuid(), $1, 'Why', $2)",
    )
    .bind(api.team.id)
    .bind(survey["id"].as_i64())
    .execute(&api.context.postgres)
    .await
    .unwrap();
    assert_eq!(
        api.get(&format!("/{}", survey["id"])).await["surveys"][0]["name"],
        "Why"
    );
    let matching = api.get("/matching_ids?search=a").await;
    assert_eq!(matching["total"], 3);

    let ids = json!([first["id"], second["id"], 0]);
    let tags = json!({"ids": ids, "action": "add", "tags": [" New "]});
    let (status, result) = api.call("POST", "/bulk_update_tags", tags).await;
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["updated"].as_array().unwrap().len(), 2);
    assert_eq!(result["updated"][0]["tags"], json!(["new", "old"]));
    assert_eq!(result["skipped"][0]["id"], 0);
    let shown = api.get(&format!("/{}", first["id"])).await;
    assert_eq!(shown["tags"], json!(["new", "old"]));

    // What needs a flag keeps it, and the others are changed.
    let dependents = api.get(&format!("/{}/dependent_flags", first["id"])).await;
    assert_eq!(dependents[0]["id"], needing["id"]);
    let ids = json!({"ids": [first["id"], second["id"], survey["id"]]});
    let (_, result) = api.call("POST", "/bulk_delete", ids).await;
    assert_eq!(
        result["deleted"],
        json!([{"id": second["id"], "key": "a2"}])
    );
    let reasons = result["errors"].to_string();
    assert!(
        reasons.contains("depend on it") && reasons.contains("Why"),
        "{reasons}"
    );
    let (_, result) = api
        .call("POST", "/bulk_archive", json!({"ids": [needing["id"]]}))
        .await;
    assert_eq!(result["failed"], json!([]));
    let shown = api.get(&format!("/{}", needing["id"])).await;
    assert_eq!(
        (&shown["archived"], &shown["active"]),
        (&json!(true), &json!(false))
    );
    for path in ["/bulk_delete", "/bulk_archive"] {
        api.refused("POST", path, json!({"ids": []})).await;
    }
    let nothing = json!({"ids": [first["id"]], "action": "add", "tags": []});
    api.refused("POST", "/bulk_update_tags", nothing).await;
}

#[tokio::test]
async fn deleted_surveys_are_left_out() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "asked", "filters": everybody()}))
        .await;
    let id = uuid::Uuid::now_v7();
    sqlx::query(
        "INSERT INTO surveys (id, team_id, name, type, linked_flag_id, start_date) \
         VALUES ($1, $2, 'Why', 'external_survey', $3, now())",
    )
    .bind(id)
    .bind(api.team.id)
    .bind(flag["id"].as_i64())
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let page = || app_flags::surveys::page(&api.context, id);
    assert!(page().await.unwrap().is_some_and(|page| page.is_open));
    let one = format!("/{}", flag["id"]);
    assert_eq!(api.get(&one).await["surveys"][0]["name"], "Why");

    let set = |to: &'static str| {
        let query = sqlx::query(to).bind(id);
        async {
            query.execute(&api.context.postgres).await.unwrap();
            app_flags::surveys::changed(api.team.id).await;
        }
    };
    set("UPDATE surveys SET deleted_at = now(), end_date = now() WHERE id = $1").await;
    assert!(page().await.unwrap().is_none());
    assert_eq!(api.get(&one).await["surveys"], json!([]));

    // Nothing holds the flag any more. The survey keeps it, for when it comes back.
    let ids = json!({"ids": [flag["id"]]});
    let (_, result) = api.call("POST", "/bulk_delete", ids).await;
    assert_eq!(result["errors"], json!([]));
    set("UPDATE surveys SET deleted_at = NULL WHERE id = $1").await;
    assert!(page().await.unwrap().is_some_and(|page| !page.is_open));
    let back = api.patch(&flag["id"], json!({"deleted": false})).await;
    assert_eq!(back["surveys"][0]["name"], "Why");
}

#[tokio::test]
async fn copies_take_what_they_need_along() {
    let api = Api::start().await;
    let base = api
        .create(json!({"key": "base", "filters": everybody()}))
        .await;
    let flag = api
        .create(json!({"key": "top", "filters": needs(&base)}))
        .await;
    let copy = json!({"target_project_ids": [api.second.id], "copy_dependencies": true});
    let (_, result) = api
        .call("POST", &format!("/{}/copy", flag["id"]), copy)
        .await;
    assert_eq!(result["success"][0]["flag_dependency_warnings"], json!([]));
    assert_eq!(result["success"][0]["active"], true);
    let there = format!("/api/projects/{}/feature_flags?key=base", api.second.id);
    let (_, found) = api.send(Some(&api.auth()), "GET", &there, "").await;
    assert_eq!(found["count"], 1);
    api.refused("GET", "/across_projects?keys=x", Value::Null)
        .await;
}

#[tokio::test]
async fn who_matches_a_condition() {
    let api = Api::start().await;
    let known = api
        .person(
            "ann",
            json!({"plan": "pro", "email": "ann@example.com", "secret": 1}),
        )
        .await;
    api.person("bob", json!({"plan": "free"})).await;
    let pro = json!({"key": "plan", "type": "person", "value": ["pro"], "operator": "exact"});
    let body = json!({"condition": {"properties": [pro]}, "with_people": true});
    let (_, result) = api.call("POST", "/user_blast_radius", body).await;
    assert_eq!(
        result,
        json!({"affected": 1, "total": 2, "people": [
            {"id": known, "distinct_id": "ann", "properties": {"email": "ann@example.com"}}]})
    );
}

/// The conditions of then, with the cohorts of now.
#[tokio::test]
async fn a_test_in_the_past() {
    let api = Api::start().await;
    let nobody = json!({"groups": [{"properties": [], "rollout_percentage": 0}]});
    let flag = api
        .create(json!({"key": "then", "filters": everybody()}))
        .await;
    sqlx::query(
        "UPDATE feature_flags SET created_at = now() - interval '2 days', \
         updated_at = now() - interval '2 days' WHERE id = $1",
    )
    .bind(flag["id"].as_i64())
    .execute(&api.context.postgres)
    .await
    .unwrap();
    sqlx::query("DELETE FROM feature_flag_versions WHERE flag_id = $1")
        .bind(flag["id"].as_i64())
        .execute(&api.context.postgres)
        .await
        .unwrap();
    api.patch(&flag["id"], json!({"filters": nobody})).await;
    let test = format!("/{}/test_evaluation", flag["id"]);
    let at = |time: chrono::DateTime<chrono::Utc>| json!({"distinct_id": "somebody", "timestamp": time.to_rfc3339()});
    let now = chrono::Utc::now();
    let day = chrono::TimeDelta::days(1);
    let (status, result) = api.call("POST", &test, at(now - day)).await;
    assert_eq!((status, &result["result"]), (200, &json!(true)), "{result}");
    let (_, result) = api
        .call("POST", &test, json!({"distinct_id": "somebody"}))
        .await;
    assert_eq!(result["result"], false);
    assert_eq!(result["conditions"][0]["reason"], "out_of_rollout_bound");
    for time in [now - day * 5, now + day] {
        api.refused("POST", &test, at(time)).await;
    }
}

#[tokio::test]
async fn insights_that_use_a_flag() {
    let api = Api::start().await;
    let flag = api
        .create(json!({"key": "a", "filters": everybody()}))
        .await;
    for (short_id, property, saved) in [
        ("uses", "$feature/a", true),
        ("other", "$feature/ab", true),
        ("once", "$feature/a", false),
    ] {
        let query = json!({"kind": "TrendsQuery", "breakdownFilter": {"breakdown": property}});
        sqlx::query(
            "INSERT INTO insights (team_id, short_id, name, query, saved) \
             VALUES ($1, $2, $2, $3, $4)",
        )
        .bind(api.team.id)
        .bind(short_id)
        .bind(query)
        .bind(saved)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    }
    let path = format!("/{}/related_insights", flag["id"]);
    let found = api.get(&path).await;
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found[0]["short_id"], "uses");
}
