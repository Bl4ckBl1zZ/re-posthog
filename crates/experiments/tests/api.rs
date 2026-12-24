//! Experiments from draft to the shipped variant, against the lane's databases.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use chrono::{DateTime, Duration, Utc};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

struct Api {
    context: Context,
    router: Router,
    team: Team,
    second: Team,
    foreign: Team,
}

impl Api {
    async fn start() -> Self {
        let mut context = testing::context();
        testing::seed(&context).await;
        let mut teams = Vec::new();
        for _ in 0..3 {
            teams.push(testing::new_team(&context).await);
        }
        teams[0].test_account_filters = json!([{
            "key": "$host", "type": "event", "operator": "is_not", "value": "localhost",
        }]);
        let all = FakeTeams(teams.iter().cloned().map(Arc::new).collect());
        context.auth = Arc::new(FakeAuth(all.clone()));
        context.teams = Arc::new(all);
        context.query = Arc::new(Engine::new(
            context.postgres.clone(),
            Database::of(&context),
            context.teams.clone(),
            context.persons.clone(),
            1_000_000,
        ));
        let router = app_experiments::routes()
            .merge(app_flags::routes())
            .merge(app_query::routes())
            .split_for_parts()
            .0
            .with_state(context.clone());
        let mut teams = teams.into_iter();
        Self {
            context,
            router,
            team: teams.next().unwrap(),
            second: teams.next().unwrap(),
            foreign: teams.next().unwrap(),
        }
    }

    async fn send(
        &self,
        auth: Option<&str>,
        method: &str,
        path: &str,
        body: Value,
    ) -> (u16, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let request = request.body(Body::from(body)).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    fn auth(&self) -> String {
        format!("Test {},{}", self.team.id, self.second.id)
    }

    async fn call(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        let path = format!("/api/projects/{}/{rest}", self.team.id);
        self.send(Some(&self.auth()), method, &path, body).await
    }

    async fn ok(&self, method: &str, rest: &str, body: Value) -> Value {
        let (status, answer) = self.call(method, rest, body).await;
        assert!((200..300).contains(&status), "{method} {rest}: {answer}");
        answer
    }

    async fn refused(&self, method: &str, rest: &str, body: Value, expected: &str) {
        let (status, answer) = self.call(method, rest, body).await;
        assert_eq!(status, 400, "{rest}: {answer}");
        let detail = answer["detail"].as_str().unwrap();
        assert!(detail.contains(expected), "{rest}: {detail}");
    }

    async fn create(&self, fields: Value) -> Value {
        let mut experiment = json!({
            "name": "Button", "feature_flag_key": "button", "allow_unknown_events": true,
        });
        for (key, value) in fields.as_object().unwrap() {
            experiment[key] = value.clone();
        }
        self.ok("POST", "experiments/", experiment).await
    }

    async fn query(&self, query: Value) -> (u16, Value) {
        let path = format!("/api/environments/{}/query/", self.team.id);
        let body = json!({"query": query, "refresh": "force_blocking"});
        self.send(Some(&self.auth()), "POST", &path, body).await
    }

    async fn result(&self, id: &Value, mut metric: Value) -> Value {
        metric["kind"] = "ExperimentMetric".into();
        let query = json!({"kind": "ExperimentQuery", "experiment_id": id, "metric": metric});
        let (status, answer) = self.query(query).await;
        assert_eq!(status, 200, "{answer}");
        answer
    }

    async fn insert(&self, rows: &[Value]) {
        let data: Vec<String> = rows.iter().map(Value::to_string).collect();
        self.context
            .clickhouse
            .statement("INSERT INTO events FORMAT JSONEachRow")
            .setting("max_partitions_per_insert_block", 0)
            .setting("date_time_input_format", "best_effort")
            .insert(data.join("\n").into(), None)
            .await
            .unwrap();
    }

    /// An event of a person at a time after the start of the experiment.
    fn event(&self, person: u32, name: &str, at: DateTime<Utc>, properties: Value) -> Value {
        let session = format!("s{person}");
        json!({
            "team_id": self.team.id.0, "uuid": Uuid::new_v4(), "event": name,
            "distinct_id": format!("d{person}"), "timestamp": at.to_rfc3339(),
            "created_at": at.to_rfc3339(), "properties": properties.to_string(),
            "elements_chain": "", "person_id": Uuid::from_u128(0xaaaa << 64 | u128::from(person)),
            "person_created_at": "2024-01-01 00:00:00", "person_properties": "{}",
            "person_mode": "full", "group_0": format!("g{}", person / 10), "group_1": "",
            "group_2": "", "group_3": "", "group_4": "", "session_id": session,
            "historical_migration": false, "version": 1,
        })
    }

    async fn flag(&self, id: &Value) -> Value {
        self.ok("GET", &format!("feature_flags/{id}"), Value::Null)
            .await
    }
}

fn event(name: &str) -> Value {
    json!({"kind": "EventsNode", "event": name})
}

fn sum(name: &str, property: &str) -> Value {
    json!({"kind": "EventsNode", "event": name, "math": "sum", "math_property": property})
}

fn mean(source: Value) -> Value {
    json!({"kind": "ExperimentMetric", "metric_type": "mean", "source": source})
}

#[tokio::test]
async fn from_draft_to_shipped() {
    let api = Api::start().await;
    let made = api
        .create(json!({
            "description": "Is green better?",
            "metrics": [mean(event("buy"))],
            "feature_flag": {"filters": {"multivariate": {"variants": [
                {"key": "control", "rollout_percentage": 34},
                {"key": "green", "rollout_percentage": 33},
                {"key": "blue", "split_percent": 33},
            ]}, "groups": [{"rollout_percentage": 80}]}},
        }))
        .await;
    let id = &made["id"];
    let at = |action: &str| format!("experiments/{id}/{action}");
    assert_eq!(made["status"], "draft");
    assert_eq!(made["feature_flag_key"], "button");
    assert_eq!(made["feature_flag"]["active"], false);
    assert_eq!(made["parameters"]["rollout_percentage"], 80);
    assert_eq!(
        made["parameters"]["feature_flag_variants"][2]["rollout_percentage"],
        33
    );
    assert_eq!(made["stats_config"]["method"], "bayesian");
    assert_eq!(made["exposure_criteria"]["filterTestAccounts"], true);
    assert_eq!(made["created_by"]["id"], 1);
    assert!(made["metrics"][0]["uuid"].is_string());
    let flag = &made["feature_flag"]["id"];

    // The flags know their experiments.
    let shown = api.flag(flag).await;
    assert_eq!(shown["experiment_set"], json!([id]));
    assert_eq!(
        shown["experiment_set_metadata"],
        json!([{"id": id, "name": "Button", "running": false}])
    );
    let list = api
        .ok("GET", "feature_flags?type=experiment", Value::Null)
        .await;
    assert_eq!(list["count"], 1);

    api.refused("POST", &at("pause"), Value::Null, "not been launched")
        .await;
    api.refused("POST", &at("end"), Value::Null, "not been launched")
        .await;
    api.refused("POST", &at("archive"), Value::Null, "must be ended")
        .await;

    // A draft can still change its variants.
    let two = json!([{"key": "control", "rollout_percentage": 50}, {"key": "green", "rollout_percentage": 50}]);
    let change = json!({"feature_flag": {"filters": {"multivariate": {"variants": two}}}});
    let changed = api.ok("PATCH", &format!("experiments/{id}/"), change).await;
    assert_eq!(
        changed["parameters"]["feature_flag_variants"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(changed["parameters"]["rollout_percentage"], 80);

    let running = api.ok("POST", &at("launch/"), json!({})).await;
    assert_eq!(running["status"], "running");
    assert_eq!(running["feature_flag"]["active"], true);
    api.refused("POST", &at("launch"), Value::Null, "already been launched")
        .await;
    let one = json!([{"key": "control", "rollout_percentage": 100}]);
    let change = json!({"feature_flag": {"filters": {"multivariate": {"variants": one}}},
        "update_feature_flag_params": true});
    api.refused("PATCH", &format!("experiments/{id}"), change, "at least 2")
        .await;
    let delete = json!({"deleted": true});
    api.refused(
        "PATCH",
        &format!("feature_flags/{flag}"),
        delete,
        "\"Button\" (ID",
    )
    .await;
    let filters = json!({"filters": {"multivariate": {"variants": one}}});
    api.refused(
        "PATCH",
        &format!("feature_flags/{flag}"),
        filters,
        "'green'",
    )
    .await;

    let paused = api.ok("POST", &at("pause"), Value::Null).await;
    assert_eq!(
        (&paused["status"], &paused["feature_flag"]["active"]),
        (&json!("paused"), &json!(false))
    );
    api.refused("POST", &at("pause"), Value::Null, "already paused")
        .await;
    let list = api
        .ok(
            "GET",
            "experiments?status=paused&search=BUTT&order=-duration",
            Value::Null,
        )
        .await;
    assert_eq!(list["results"][0]["id"], *id);
    let list = api
        .ok("GET", "experiments?status=running", Value::Null)
        .await;
    assert_eq!(list["count"], 0);
    assert_eq!(
        api.ok("POST", &at("resume"), Value::Null).await["status"],
        "running"
    );

    let wrong = json!({"variant_key": "red"});
    api.refused("POST", &at("ship_variant"), wrong, "not found")
        .await;
    let ship = json!({"variant_key": "green", "conclusion": "won", "release_to_everyone": true});
    let shipped = api.ok("POST", &at("ship_variant"), ship).await;
    assert_eq!(
        (&shipped["status"], &shipped["conclusion"]),
        (&json!("stopped"), &json!("won"))
    );
    let filters = &shipped["feature_flag"]["filters"];
    assert_eq!(
        filters["multivariate"]["variants"][1]["rollout_percentage"],
        100
    );
    assert_eq!(
        filters["multivariate"]["variants"][0]["rollout_percentage"],
        0
    );
    assert_eq!(filters["groups"].as_array().unwrap().len(), 2);
    assert_eq!(filters["groups"][0]["rollout_percentage"], 100);
    api.refused("POST", &at("end"), Value::Null, "already ended")
        .await;

    // The flag still serves people, so it only goes too if somebody says so.
    let kept = api.ok("POST", &at("archive"), Value::Null).await;
    assert_eq!(
        (&kept["archived"], &kept["feature_flag"]["archived"]),
        (&json!(true), &json!(false))
    );
    api.ok("POST", &at("unarchive"), Value::Null).await;
    let disable = json!({"disable_feature_flag": true});
    let gone = api.ok("POST", &at("archive"), disable).await;
    assert_eq!(gone["feature_flag"]["archived"], true);
    assert_eq!(api.ok("GET", "experiments", Value::Null).await["count"], 0);
    assert_eq!(
        api.ok("GET", "experiments?archived=true", Value::Null)
            .await["count"],
        1
    );
    let back = api.ok("POST", &at("unarchive"), Value::Null).await;
    assert_eq!(back["feature_flag"]["archived"], false);
    assert_eq!(back["feature_flag"]["active"], false);

    let draft = api.ok("POST", &at("reset"), Value::Null).await;
    assert_eq!(
        (&draft["status"], &draft["conclusion"]),
        (&json!("draft"), &Value::Null)
    );
    let log = api.ok("GET", &at("activity?limit=50"), Value::Null).await;
    let actions: Vec<&str> = log["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["activity"].as_str().unwrap())
        .collect();
    for expected in ["created", "updated", "paused", "resumed", "variant_shipped"] {
        assert!(actions.contains(&expected), "{actions:?}");
    }
    assert_eq!(
        actions
            .iter()
            .filter(|action| **action == "created")
            .count(),
        1
    );

    api.ok("PATCH", &format!("experiments/{id}"), delete_body())
        .await;
    assert_eq!(
        api.call("GET", &format!("experiments/{id}"), Value::Null)
            .await
            .0,
        404
    );
    let restored = api
        .ok(
            "PATCH",
            &format!("experiments/{id}"),
            json!({"deleted": false}),
        )
        .await;
    assert_eq!(restored["deleted"], false);
}

fn delete_body() -> Value {
    json!({"deleted": true})
}

#[tokio::test]
async fn copies_holdouts_and_shared_metrics() {
    let api = Api::start().await;
    let wrong = json!({"name": "Half", "filters": [{"rollout_percentage": 120}]});
    api.refused("POST", "experiment_holdouts/", wrong, "between 0 and 100")
        .await;
    let half = json!({"name": "Half", "filters": [{"properties": [], "rollout_percentage": 5}]});
    let holdout = api.ok("POST", "experiment_holdouts/", half).await;
    let key = format!("holdout-{}", holdout["id"]);
    assert_eq!(holdout["filters"][0]["variant"], key);

    let query = mean(sum("buy", "price"));
    let shared = json!({"name": "Revenue", "query": query});
    let shared = api.ok("POST", "experiment_saved_metrics/", shared).await;
    let again = json!({"name": "REVENUE", "query": query});
    api.refused("POST", "experiment_saved_metrics/", again, "already exists")
        .await;
    let old = json!({"name": "Old", "query": {"kind": "ExperimentTrendsQuery"}});
    api.refused("POST", "experiment_saved_metrics/", old, "legacy")
        .await;

    let first = mean(event("buy"));
    let made = api
        .create(json!({
            "holdout_id": holdout["id"], "metrics": [first],
            "saved_metrics_ids": [{"id": shared["id"], "metadata": {"type": "secondary"}}],
        }))
        .await;
    let id = &made["id"];
    assert_eq!(made["holdout"]["name"], "Half");
    let stored = &made["feature_flag"]["filters"]["holdout"];
    assert_eq!(
        *stored,
        json!({"id": holdout["id"], "exclusion_percentage": 5})
    );
    assert_eq!(made["saved_metrics"][0]["name"], "Revenue");
    assert_eq!(
        made["saved_metrics"][0]["query"]["uuid"],
        shared["query"]["uuid"]
    );

    // The share of the holdout is that in the flags.
    let path = format!("experiment_holdouts/{}", holdout["id"]);
    api.ok(
        "PATCH",
        &path,
        json!({"filters": [{"rollout_percentage": 10}]}),
    )
    .await;
    let flag = api.flag(&made["feature_flag"]["id"]).await;
    assert_eq!(flag["filters"]["holdout"]["exclusion_percentage"], 10);

    // A copy has metrics of its own, and keeps the shared ones.
    let copy = json!({"feature_flag_key": "button-2"});
    let copy = api
        .ok("POST", &format!("experiments/{id}/duplicate/"), copy)
        .await;
    assert_eq!(
        (&copy["name"], &copy["status"]),
        (&json!("Button (Copy)"), &json!("draft"))
    );
    assert_eq!(copy["feature_flag"]["key"], "button-2");
    assert_ne!(copy["metrics"][0]["uuid"], made["metrics"][0]["uuid"]);
    assert_eq!(copy["saved_metrics"][0]["saved_metric"], shared["id"]);
    let again = api
        .ok("POST", &format!("experiments/{id}/duplicate"), Value::Null)
        .await;
    assert_eq!(again["name"], "Button (Copy) 1");
    assert_eq!(again["feature_flag"]["id"], made["feature_flag"]["id"]);

    // To another project of the caller, without the shared metric. Not to a foreign one.
    let path = format!("experiments/{id}/copy_to_project/");
    let there = json!({"target_team_id": api.second.id});
    let there = api.ok("POST", &path, there).await;
    assert_eq!(there["feature_flag"]["team_id"], api.second.id.0);
    assert_eq!(there["saved_metrics"], json!([]));
    let foreign = json!({"target_team_id": api.foreign.id});
    assert_eq!(api.call("POST", &path, foreign).await.0, 404);

    let path = format!("experiment_saved_metrics/{}", shared["id"]);
    let changed = api
        .ok("PATCH", &path, json!({"description": "All of it"}))
        .await;
    assert_eq!(changed["linked_experiments"].as_array().unwrap().len(), 3);
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(api.call("GET", &path, Value::Null).await.0, 404);
    let path = format!("experiment_holdouts/{}", holdout["id"]);
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    let left = api
        .ok("GET", &format!("experiments/{id}"), Value::Null)
        .await;
    assert_eq!(
        (&left["holdout"], &left["saved_metrics"]),
        (&Value::Null, &json!([]))
    );
    assert_eq!(left["feature_flag"]["filters"]["holdout"], Value::Null);
}

#[tokio::test]
async fn bad_input() {
    let api = Api::start().await;
    let body = |fields: Value| {
        let mut body = json!({"name": "X", "feature_flag_key": "x", "allow_unknown_events": true});
        for (key, value) in fields.as_object().unwrap() {
            body[key] = value.clone();
        }
        body
    };
    let variants = |keys: &[&str]| {
        let variants: Vec<Value> = keys
            .iter()
            .map(|key| json!({"key": key, "rollout_percentage": 100 / keys.len()}))
            .collect();
        json!({"filters": {"multivariate": {"variants": variants}}})
    };
    for (fields, expected) in [
        (json!({"name": null}), "required"),
        (json!({"name": " "}), "blank"),
        (json!({"feature_flag_key": ""}), "required"),
        (json!({"feature_flag_key": "a b"}), "Only letters"),
        (json!({"feature_flag": variants(&["only"])}), "at least 2"),
        (
            json!({"type": "web", "feature_flag": variants(&["a", "b"])}),
            "'control'",
        ),
        (json!({"type": "other"}), "not a valid choice"),
        (json!({"metrics": {}}), "must be a list"),
        (
            json!({"metrics": [{"kind": "ExperimentMetric"}]}),
            "index 0",
        ),
        (
            json!({"metrics": [mean(json!({"kind": "ActionsNode", "id": 999999999}))]}),
            "Action(s)",
        ),
        (
            json!({"metrics": [mean(event("nothing"))], "allow_unknown_events": false}),
            "'nothing'",
        ),
        (
            json!({"stats_config": {"method": "magic"}}),
            "Invalid stats method",
        ),
        (
            json!({"stats_config": {"baseline_variant_key": "z"}}),
            "Invalid baseline",
        ),
        (
            json!({"excluded_variants": ["control"]}),
            "baseline variant",
        ),
        (json!({"excluded_variants": ["z"]}), "unknown variants"),
        (json!({"excluded_variants": ["test"]}), "at least one test"),
        (json!({"exposure_criteria": {"x": 1}}), "unknown key"),
        (json!({"holdout_id": 999999999}), "does not exist"),
        (
            json!({"saved_metrics_ids": [{"id": 999999999}]}),
            "does not exist",
        ),
        (json!({"conclusion": "maybe"}), "not a valid choice"),
        (
            json!({"running_time_calculation": {"x": 1}}),
            "unknown keys",
        ),
        (json!({"end_date": "2026-01-01T00:00:00Z"}), "not started"),
        (
            json!({"start_date": "2026-01-02T00:00:00Z", "end_date": "2026-01-01T00:00:00Z"}),
            "after start",
        ),
    ] {
        api.refused("POST", "experiments/", body(fields), expected)
            .await;
    }
    // Nothing is left of those, also no flag.
    assert_eq!(api.ok("GET", "experiments", Value::Null).await["count"], 0);
    assert_eq!(
        api.ok("GET", "feature_flags", Value::Null).await["count"],
        0
    );

    // Without `control`, the first variant is the baseline, and that is written down.
    let made = api
        .ok(
            "POST",
            "experiments",
            body(json!({"feature_flag": variants(&["a", "b"])})),
        )
        .await;
    assert_eq!(made["stats_config"]["baseline_variant_key"], "a");
    let path = format!("experiments/{}", made["id"]);
    let stale = json!({"name": "Y", "version": made["version"].as_i64().unwrap() - 1});
    assert_eq!(api.call("PATCH", &path, stale).await.0, 409);
    api.refused(
        "PATCH",
        &path,
        json!({"feature_flag_key": "z"}),
        "Can't update",
    )
    .await;
    api.refused("GET", "experiments?order=x", Value::Null, "Invalid order")
        .await;
    api.refused("GET", "experiments?status=x", Value::Null, "not a status")
        .await;
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 405);

    let query = |id: &Value, metric: Value| json!({"kind": "ExperimentQuery", "experiment_id": id, "metric": metric});
    let (status, answer) = api.query(query(&made["id"], mean(event("buy")))).await;
    assert_eq!(status, 400, "a draft has no results: {answer}");
    api.ok("POST", &format!("{path}/launch"), Value::Null).await;
    for (source, expected) in [
        (
            json!({"kind": "EventsNode", "event": "x", "math": "hogql", "math_hogql": "sum(a) / count()"}),
            "single aggregation",
        ),
        (
            json!({"kind": "EventsNode", "event": "x", "math": "hogql", "math_hogql": "sum("}),
            "",
        ),
        (
            json!({"kind": "EventsNode", "event": "x", "properties": [{"type": "event", "key": "a", "operator": "odd", "value": 1}]}),
            "",
        ),
    ] {
        let (status, answer) = api.query(query(&made["id"], mean(source))).await;
        assert_eq!(status, 400, "{answer}");
        assert!(
            answer["detail"].as_str().unwrap().contains(expected),
            "{answer}"
        );
    }
}

#[tokio::test]
async fn access() {
    let api = Api::start().await;
    let made = api.create(json!({})).await;
    let shared = json!({"name": "M", "query": mean(event("buy"))});
    let shared = api.ok("POST", "experiment_saved_metrics", shared).await;
    let holdout = json!({"name": "H", "filters": [{"rollout_percentage": 5}]});
    let holdout = api.ok("POST", "experiment_holdouts", holdout).await;
    let team = api.team.id;
    let own = [
        format!("experiments/{}", made["id"]),
        format!("experiment_saved_metrics/{}", shared["id"]),
        format!("experiment_holdouts/{}", holdout["id"]),
    ];
    let stranger = format!("Test {}", api.foreign.id);
    let reader = format!("Test {team} member readonly");
    for rest in &own {
        let path = format!("/api/projects/{team}/{rest}");
        assert_eq!(api.send(None, "GET", &path, Value::Null).await.0, 401);
        assert_eq!(
            api.send(Some(&stranger), "GET", &path, Value::Null).await.0,
            404
        );
        assert_eq!(
            api.send(Some(&reader), "GET", &path, Value::Null).await.0,
            200
        );
        let change = json!({"name": "Mine"});
        assert_eq!(
            api.send(Some(&reader), "PATCH", &path, change.clone())
                .await
                .0,
            403
        );
        // The same id below another project of the same person.
        let other = format!("/api/projects/{}/{rest}", api.second.id);
        assert_eq!(
            api.send(Some(&api.auth()), "GET", &other, Value::Null)
                .await
                .0,
            404
        );
        assert_eq!(
            api.send(Some(&api.auth()), "PATCH", &other, change).await.0,
            404
        );
    }
    for action in ["launch", "pause", "end", "archive", "reset", "duplicate"] {
        let path = format!("/api/projects/{team}/{}/{action}", own[0]);
        assert_eq!(
            api.send(Some(&reader), "POST", &path, Value::Null).await.0,
            403,
            "{action}"
        );
        let other = format!("/api/projects/{}/{}/{action}", api.second.id, own[0]);
        assert_eq!(
            api.send(Some(&api.auth()), "POST", &other, Value::Null)
                .await
                .0,
            404,
            "{action}"
        );
    }
    // Neither can another project's experiment use them, or ask for results.
    for fields in [
        json!({"holdout_id": holdout["id"]}),
        json!({"saved_metrics_ids": [{"id": shared["id"]}]}),
    ] {
        let mut body = json!({"name": "X", "feature_flag_key": "x"});
        for (key, value) in fields.as_object().unwrap() {
            body[key] = value.clone();
        }
        let path = format!("/api/projects/{}/experiments", api.second.id);
        assert_eq!(
            api.send(Some(&api.auth()), "POST", &path, body).await.0,
            400
        );
    }
    let path = format!("/api/environments/{}/query/", api.second.id);
    for kind in ["ExperimentQuery", "ExperimentExposureQuery"] {
        let query = json!({"query": {"kind": kind, "experiment_id": made["id"], "metric": mean(event("buy"))}});
        assert_eq!(
            api.send(Some(&api.auth()), "POST", &path, query).await.0,
            404
        );
    }
}

/// 60 people for each of two variants, whose numbers can be counted by hand.
async fn with_events(api: &Api) -> (Value, DateTime<Utc>) {
    let start = Utc::now() - Duration::days(20);
    let made = api
        .create(json!({"start_date": start.to_rfc3339(), "exposure_criteria": {"filterTestAccounts": true}}))
        .await;
    assert_eq!(made["status"], "running");
    let first = start + Duration::days(1);
    let hours = |hours: i64| first + Duration::hours(hours);
    let mut rows = Vec::new();
    let shown =
        |variant: &str| json!({"$feature_flag": "button", "$feature_flag_response": variant});
    for person in 0..120_u32 {
        let variant = if person < 60 { "control" } else { "test" };
        let place = person % 60;
        rows.push(api.event(person, "$feature_flag_called", first, shown(variant)));
        // Before they saw it.
        rows.push(api.event(person, "buy", hours(-2), json!({"price": place})));
        rows.push(api.event(person, "visit", hours(1), json!({})));
        // 20 of control and 30 of test buy, for 10 each, and for 20 two days later.
        if place < if variant == "test" { 30 } else { 20 } {
            rows.push(api.event(person, "buy", hours(2), json!({"price": 10})));
            rows.push(api.event(person, "buy", hours(50), json!({"price": 20})));
        }
    }
    // Saw both, saw a variant that is not one, saw another flag, and is on the team.
    rows.push(api.event(500, "$feature_flag_called", first, shown("control")));
    rows.push(api.event(500, "$feature_flag_called", hours(1), shown("test")));
    rows.push(api.event(500, "buy", hours(2), json!({"price": 1000})));
    rows.push(api.event(501, "$feature_flag_called", first, shown("other")));
    let other = json!({"$feature_flag": "menu", "$feature_flag_response": "test"});
    rows.push(api.event(502, "$feature_flag_called", first, other));
    let mut local = shown("test");
    local["$host"] = "localhost".into();
    rows.push(api.event(503, "$feature_flag_called", first, local));
    api.insert(&rows).await;
    (made, first)
}

fn counts(answer: &Value) -> [Value; 6] {
    let (control, test) = (&answer["baseline"], &answer["variant_results"][0]);
    assert_eq!(
        (&control["key"], &test["key"]),
        (&json!("control"), &json!("test"))
    );
    [control, test]
        .map(|one| [&one["number_of_samples"], &one["sum"], &one["sum_squares"]])
        .concat()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap()
}

fn numbers<const N: usize>(numbers: [i64; N]) -> [Value; N] {
    numbers.map(|number| json!(number))
}

#[tokio::test]
async fn results_of_all_metrics() {
    let api = Api::start().await;
    let (made, _) = with_events(&api).await;
    let id = &made["id"];

    // Mean: the number of events, and the sum of a property.
    let answer = api
        .result(id, json!({"metric_type": "mean", "source": event("buy")}))
        .await;
    assert_eq!(counts(&answer), numbers([60, 40, 80, 60, 60, 120]));
    let test = &answer["variant_results"][0];
    assert_eq!(test["method"], "bayesian");
    let chance = test["chance_to_win"].as_f64().unwrap();
    assert!((0.92..0.94).contains(&chance), "{test}");
    let revenue = json!({"metric_type": "mean", "source": sum("buy", "price")});
    let answer = api.result(id, revenue.clone()).await;
    assert_eq!(counts(&answer), numbers([60, 600, 18_000, 60, 900, 27_000]));

    // Only what happens within a day, and with a limit for large values.
    let mut day = revenue.clone();
    day["conversion_window"] = 1.into();
    day["conversion_window_unit"] = "day".into();
    let answer = api.result(id, day).await;
    assert_eq!(counts(&answer), numbers([60, 200, 2_000, 60, 300, 3_000]));
    let mut limited = revenue.clone();
    limited["upper_bound_percentile"] = json!(0.5);
    let answer = api.result(id, limited).await;
    assert_eq!(counts(&answer), numbers([60, 0, 0, 60, 0, 0]));
    assert_eq!(
        answer["baseline"]["validation_failures"],
        json!(["baseline-mean-is-zero"])
    );
    let mut reached = json!({"metric_type": "mean", "source": event("buy"), "threshold": 2});
    let answer = api.result(id, reached.clone()).await;
    assert_eq!(counts(&answer), numbers([60, 20, 20, 60, 30, 30]));
    reached["threshold"] = 3.into();
    assert_eq!(
        counts(&api.result(id, reached).await),
        numbers([60, 0, 0, 60, 0, 0])
    );

    // Other ways to count.
    for (math, expected) in [
        (
            json!({"math": "max", "math_property": "price"}),
            [60, 400, 8_000, 60, 600, 12_000],
        ),
        (
            json!({"math": "avg", "math_property": "price"}),
            [60, 300, 4_500, 60, 450, 6_750],
        ),
        (json!({"math": "dau"}), [60, 20, 20, 60, 30, 30]),
        (json!({"math": "unique_session"}), [60, 20, 20, 60, 30, 30]),
        (
            json!({"math": "hogql", "math_hogql": "sum(toFloat(properties.price) * 2)"}),
            [60, 1_200, 72_000, 60, 1_800, 108_000],
        ),
        (
            json!({"math": "hogql", "math_hogql": "count()"}),
            [60, 40, 80, 60, 60, 120],
        ),
        (
            json!({"properties": [{"type": "event", "key": "price", "operator": "gt", "value": 15}]}),
            [60, 20, 20, 60, 30, 30],
        ),
    ] {
        let mut source = event("buy");
        for (key, value) in math.as_object().unwrap() {
            source[key] = value.clone();
        }
        let answer = api
            .result(id, json!({"metric_type": "mean", "source": source}))
            .await;
        assert_eq!(counts(&answer), numbers(expected), "{math}");
    }

    // Funnel: visit, then buy. Nobody buys first.
    let funnel = |steps: [&str; 2]| json!({"metric_type": "funnel", "series": steps.map(event)});
    let answer = api.result(id, funnel(["visit", "buy"])).await;
    assert_eq!(counts(&answer), numbers([60, 20, 20, 60, 30, 30]));
    assert_eq!(answer["baseline"]["step_counts"], json!([60, 20]));
    assert_eq!(answer["variant_results"][0]["step_counts"], json!([60, 30]));
    let answer = api.result(id, funnel(["buy", "visit"])).await;
    assert_eq!(answer["baseline"]["step_counts"], json!([20, 0]));
    assert_eq!(
        answer["baseline"]["validation_failures"],
        json!(["not-enough-metric-data", "baseline-mean-is-zero"])
    );
    assert!(answer["variant_results"][0].get("chance_to_win").is_none());
    let mut any = funnel(["buy", "visit"]);
    any["funnel_order_type"] = "unordered".into();
    assert_eq!(
        counts(&api.result(id, any.clone()).await),
        numbers([60, 20, 20, 60, 30, 30])
    );
    any["conversion_window"] = 3.into();
    any["conversion_window_unit"] = "hour".into();
    assert_eq!(
        counts(&api.result(id, any).await),
        numbers([60, 20, 20, 60, 30, 30])
    );
    let mut quick = funnel(["visit", "buy"]);
    quick["conversion_window"] = 90.into();
    quick["conversion_window_unit"] = "minute".into();
    let answer = api.result(id, quick).await;
    assert_eq!(answer["variant_results"][0]["step_counts"], json!([60, 0]));

    // Ratio: money for each purchase.
    let ratio = json!({"metric_type": "ratio", "numerator": sum("buy", "price"), "denominator": event("buy")});
    let answer = api.result(id, ratio).await;
    assert_eq!(counts(&answer), numbers([60, 600, 18_000, 60, 900, 27_000]));
    let test = &answer["variant_results"][0];
    assert_eq!(test["denominator_sum"], 60);
    assert_eq!(test["denominator_sum_squares"], 120);
    assert_eq!(test["numerator_denominator_sum_product"], 1_800);

    // Retention: buys, and buys again two days later.
    let retention = |from: i64, to: i64, start: Value| {
        json!({
            "metric_type": "retention", "start_event": start, "completion_event": event("buy"),
            "retention_window_start": from, "retention_window_end": to,
            "retention_window_unit": "day", "start_handling": "first_seen",
        })
    };
    let answer = api.result(id, retention(2, 2, event("buy"))).await;
    assert_eq!(counts(&answer), numbers([20, 20, 20, 30, 30, 30]));
    assert_eq!(answer["baseline"]["denominator_sum"], 20);
    let answer = api.result(id, retention(4, 9, event("buy"))).await;
    assert_eq!(counts(&answer), numbers([20, 0, 0, 30, 0, 0]));
    let mut exposed = retention(0, 5, json!({"kind": "ExperimentExposureNode"}));
    exposed.as_object_mut().unwrap().remove("start_handling");
    let answer = api.result(id, exposed).await;
    assert_eq!(counts(&answer), numbers([60, 20, 20, 60, 30, 30]));
}

#[tokio::test]
async fn settings_of_results() {
    let api = Api::start().await;
    let (made, first) = with_events(&api).await;
    let id = &made["id"];
    let path = format!("experiments/{id}");
    let visits = json!({"metric_type": "mean", "source": event("buy")});

    let config = json!({"stats_config": {"method": "frequentist", "frequentist": {"alpha": 0.2}}});
    api.ok("PATCH", &path, config).await;
    let answer = api.result(id, visits.clone()).await;
    let test = &answer["variant_results"][0];
    assert_eq!(test["method"], "frequentist");
    // Welch's test for 20 and 30 of 60 people with two purchases each.
    let p_value = test["p_value"].as_f64().unwrap();
    assert!((0.13..0.15).contains(&p_value), "{test}");
    assert_eq!(test["significant"], true);

    // With what they bought before, the interval gets another width.
    let width = |answer: &Value| {
        let interval = &answer["variant_results"][0]["confidence_interval"];
        interval[1].as_f64().unwrap() - interval[0].as_f64().unwrap()
    };
    let plain = width(
        &api.result(
            id,
            json!({"metric_type": "mean", "source": sum("buy", "price")}),
        )
        .await,
    );
    let config = json!({"stats_config": {"method": "frequentist", "cuped": {"enabled": true, "lookback_days": 7}}});
    api.ok("PATCH", &path, config).await;
    let answer = api
        .result(
            id,
            json!({"metric_type": "mean", "source": sum("buy", "price")}),
        )
        .await;
    assert_eq!(answer["baseline"]["covariate_sum"], (0..60).sum::<i64>());
    assert!(width(&answer) != plain);
    api.ok(
        "PATCH",
        &path,
        json!({"stats_config": {"baseline_variant_key": "test"}}),
    )
    .await;
    let answer = api.result(id, visits.clone()).await;
    assert_eq!(answer["baseline"]["key"], "test");

    // Who saw both counts for the first.
    let criteria = |value: Value| json!({"exposure_criteria": value, "stats_config": {}});
    api.ok(
        "PATCH",
        &path,
        criteria(json!({"multiple_variant_handling": "first_seen"})),
    )
    .await;
    let answer = api.result(id, visits.clone()).await;
    assert_eq!(counts(&answer)[..2], numbers([61, 41]));
    api.ok(
        "PATCH",
        &path,
        criteria(json!({"filterTestAccounts": false})),
    )
    .await;
    assert_eq!(counts(&api.result(id, visits.clone()).await)[3], 61);

    // Counting starts with a purchase: the one before the flag was called does not count.
    let active = json!({"activation_config": {"kind": "ExperimentEventExposureConfig", "event": "buy", "properties": []}});
    api.ok("PATCH", &path, criteria(active)).await;
    let answer = api.result(id, visits.clone()).await;
    assert_eq!(counts(&answer), numbers([20, 40, 80, 30, 60, 120]));
    // An own event for the exposure has the variant in another property.
    let own = json!({"exposure_config": {"kind": "ExperimentEventExposureConfig", "event": "seen", "properties": []}});
    api.ok("PATCH", &path, criteria(own)).await;
    let seen = |person, variant: &str| {
        api.event(person, "seen", first, json!({"$feature/button": variant}))
    };
    api.insert(&[seen(1, "control"), seen(61, "test"), seen(62, "test")])
        .await;
    let answer = api.result(id, visits.clone()).await;
    assert_eq!(counts(&answer), numbers([1, 2, 4, 2, 4, 8]));
    assert!(
        answer["baseline"]["validation_failures"]
            .to_string()
            .contains("not-enough-exposures")
    );

    // An action instead of an event.
    let action: i64 = sqlx::query_scalar(
        "INSERT INTO actions (project_id, name, steps) VALUES ($1, 'Buys', $2) RETURNING id",
    )
    .bind(api.team.project_id)
    .bind(json!([{"event": "buy", "properties": [{"type": "event", "key": "price", "operator": "gt", "value": 15}]}]))
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    api.ok("PATCH", &path, criteria(json!({}))).await;
    let source = json!({"kind": "ActionsNode", "id": action});
    let answer = api
        .result(id, json!({"metric_type": "mean", "source": source}))
        .await;
    assert_eq!(counts(&answer), numbers([60, 20, 20, 60, 30, 30]));

    // Only people whose window is over: with 30 days, nobody yet.
    api.ok("PATCH", &path, json!({"only_count_matured_users": true}))
        .await;
    let mut late = visits.clone();
    late["conversion_window"] = 30.into();
    late["conversion_window_unit"] = "day".into();
    assert_eq!(
        counts(&api.result(id, late).await),
        numbers([0, 0, 0, 0, 0, 0])
    );

    // What happens after the end does not count.
    let end = first + Duration::hours(10);
    api.ok(
        "PATCH",
        &path,
        json!({"end_date": end.to_rfc3339(), "only_count_matured_users": false}),
    )
    .await;
    assert_eq!(
        counts(&api.result(id, visits).await),
        numbers([60, 20, 20, 60, 30, 30])
    );
}

#[tokio::test]
async fn exposures_and_groups() {
    let api = Api::start().await;
    let (made, first) = with_events(&api).await;
    let query = |id: &Value| json!({"kind": "ExperimentExposureQuery", "experiment_id": id});
    let (status, answer) = api.query(query(&made["id"])).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        answer["total_exposures"],
        json!({"control": 60, "test": 60, "$multiple": 1})
    );
    let control = &answer["timeseries"][0];
    assert_eq!(control["days"].as_array().unwrap().len(), 21);
    let day = first.date_naive().to_string();
    let place = control["days"]
        .as_array()
        .unwrap()
        .iter()
        .position(|d| *d == day)
        .unwrap();
    assert_eq!(control["exposure_counts"][place - 1], 0);
    assert_eq!(control["exposure_counts"][20], 60);
    assert_eq!(answer["sample_ratio_mismatch"]["p_value"], 1.0);

    // For a flag on groups, the ten people of a group are one.
    let start = made["start_date"].clone();
    let grouped = json!({"name": "Groups", "feature_flag_key": "groups", "start_date": start,
        "feature_flag": {"filters": {"aggregation_group_type_index": 0}}});
    let grouped = api.ok("POST", "experiments", grouped).await;
    let rows: Vec<Value> = (0..120)
        .map(|person| {
            let variant = if person < 60 { "control" } else { "test" };
            let properties = json!({"$feature_flag": "groups", "$feature_flag_response": variant});
            api.event(person, "$feature_flag_called", first, properties)
        })
        .collect();
    api.insert(&rows).await;
    let metric = json!({"metric_type": "mean", "source": event("buy")});
    let answer = api.result(&grouped["id"], metric).await;
    assert_eq!(counts(&answer), numbers([6, 40, 800, 6, 60, 1_200]));

    let draft = api
        .ok(
            "POST",
            "experiments",
            json!({"name": "D", "feature_flag_key": "d"}),
        )
        .await;
    let (status, answer) = api.query(query(&draft["id"])).await;
    assert_eq!((status, &answer["timeseries"]), (200, &json!([])));
}

#[tokio::test]
async fn parts_quantiles_and_the_time_before() {
    let api = Api::start().await;
    let start = Utc::now() - Duration::days(20);
    let made = api.create(json!({"start_date": start.to_rfc3339()})).await;
    let id = &made["id"];
    let first = start + Duration::days(1);
    let hours = |hours: i64| first + Duration::hours(hours);
    let mut rows = Vec::new();
    for person in 0..120_u32 {
        let (variant, place) = (if person < 60 { "control" } else { "test" }, person % 60);
        let mut shown = json!({"$feature_flag": "button", "$feature_flag_response": variant});
        if place % 2 == 0 {
            shown["$browser"] = "Chrome".into();
        }
        rows.push(api.event(person, "$feature_flag_called", first, shown.clone()));
        // Only the first time counts.
        shown["$browser"] = "Safari".into();
        rows.push(api.event(person, "$feature_flag_called", hours(1), shown));
        for load in 1..=3 {
            let shift = if variant == "test" { 5 } else { 0 };
            let ms = json!({"ms": place * 10 + load + shift});
            rows.push(api.event(person, "load", hours(1), ms));
        }
        rows.push(api.event(person, "load", hours(1), json!({"ms": "unknown"})));
        if place < 15 {
            rows.push(api.event(person, "buy", hours(-30), json!({"price": 1})));
        }
        if place < if variant == "test" { 30 } else { 20 } {
            rows.push(api.event(person, "buy", hours(2), json!({"price": place})));
        }
    }
    api.insert(&rows).await;

    let browser = json!({"breakdowns": [{"property": "$browser", "type": "event"}]});
    let mut metric =
        json!({"metric_type": "mean", "source": event("buy"), "breakdownFilter": browser});
    let answer = api.result(id, metric.clone()).await;
    assert_eq!(counts(&answer), numbers([60, 20, 20, 60, 30, 30]));
    let parts = answer["breakdown_results"].as_array().unwrap();
    assert_eq!(parts.len(), 2, "{parts:?}");
    let names = ["$$_posthog_breakdown_null_$$", "Chrome"];
    for (part, name) in parts.iter().zip(names) {
        assert_eq!(part["breakdown_value"], json!([name]));
        assert_eq!(
            (
                &part["baseline"]["number_of_samples"],
                &part["baseline"]["sum"]
            ),
            (&json!(30), &json!(10))
        );
        let test = &part["variants"][0];
        assert_eq!(
            (&test["sum"], &test["validation_failures"][0]),
            (&json!(15), &json!("not-enough-exposures"))
        );
    }
    // Limits are those of each part, and the other metrics can be divided too.
    metric["upper_bound_percentile"] = json!(0.99);
    let two = json!({"breakdowns": [{"property": "$browser"},
        {"property": "name", "type": "group", "group_type_index": 0},
        {"property": "upper(properties.$browser)", "type": "hogql"}]});
    for mut metric in [
        metric,
        json!({"metric_type": "funnel", "series": [event("load"), event("buy")]}),
        json!({"metric_type": "funnel", "series": [event("load"), event("buy")],
            "funnel_order_type": "unordered"}),
        json!({"metric_type": "ratio", "numerator": sum("buy", "price"),
            "denominator": event("buy"),
            "numerator_outlier_handling": {"upper_bound_percentile": 0.9}}),
        json!({"metric_type": "retention", "start_event": event("load"),
            "completion_event": event("buy"), "retention_window_start": 0,
            "retention_window_end": 7, "retention_window_unit": "day"}),
        json!({"metric_type": "retention", "start_event": {"kind": "ExperimentExposureNode"},
            "completion_event": event("buy"), "retention_window_start": 0,
            "retention_window_end": 7, "retention_window_unit": "day"}),
    ] {
        metric["breakdownFilter"] = two.clone();
        let divided = api.result(id, metric.clone()).await;
        let parts = divided["breakdown_results"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "{metric}");
        assert_eq!(parts[1]["breakdown_value"][2], "CHROME", "{metric}");
        metric["breakdownFilter"] = Value::Null;
        metric["numerator_outlier_handling"] = Value::Null;
        let whole = api.result(id, metric.clone()).await;
        assert!(whole.get("breakdown_results").is_none());
        for of in ["number_of_samples", "denominator_sum"] {
            assert_eq!(divided["baseline"][of], whole["baseline"][of], "{metric}");
        }
    }

    // Half of the pages of the control group load within 301 ms.
    let mut half = json!({"metric_type": "quantile", "quantile": 0.5,
        "source": {"kind": "EventsNode", "event": "load", "math_property": "ms"}});
    let answer = api.result(id, half.clone()).await;
    let base = &answer["baseline"];
    assert_eq!(counts(&answer), numbers([60, 91, 271, 60, 91, 271]));
    assert_eq!(
        (&base["denominator_sum"], &base["denominator_sum_squares"]),
        (&json!(180), &json!(540))
    );
    assert_eq!(base["numerator_denominator_sum_product"], 273);
    assert_eq!(base["quantile_grid"][0], 301);
    let test = &answer["variant_results"][0];
    assert_eq!(test["quantile_grid"][0], 306);
    assert!(
        test["credible_interval"][0].as_f64().unwrap() < 0.0,
        "{test}"
    );
    half["breakdownFilter"] = browser;
    let answer = api.result(id, half).await;
    assert_eq!(counts(&answer), numbers([60, 91, 271, 60, 91, 271]));
    let chrome = &answer["breakdown_results"][1]["baseline"];
    assert_eq!(
        (&chrome["quantile_grid"][0], &chrome["denominator_sum"]),
        (&json!(301), &json!(90))
    );

    // 15 of each variant had bought before, and all of them bought again.
    let funnel = json!({"metric_type": "funnel", "series": [event("load"), event("buy")]});
    let plain = api.result(id, funnel.clone()).await;
    let config = json!({"stats_config": {"method": "bayesian", "cuped": {"enabled": true}}});
    api.ok("PATCH", &format!("experiments/{id}"), config).await;
    let exact = api.result(id, funnel.clone()).await;
    assert_eq!(counts(&exact), numbers([60, 20, 20, 60, 30, 30]));
    assert_eq!(exact["baseline"]["step_counts"], json!([60, 20]));
    for of in [
        "covariate_sum",
        "covariate_sum_squares",
        "covariate_sum_product",
    ] {
        assert_eq!(exact["baseline"][of], 15);
        assert!(plain["baseline"].get(of).is_none());
    }
    let width = |answer: &Value| {
        let interval = &answer["variant_results"][0]["credible_interval"];
        interval[1].as_f64().unwrap() - interval[0].as_f64().unwrap()
    };
    assert!(width(&exact) < width(&plain));
    let mut unordered = funnel;
    unordered["funnel_order_type"] = "unordered".into();
    let unordered = api.result(id, unordered).await;
    assert!(unordered["baseline"].get("covariate_sum").is_none());
}

#[tokio::test]
async fn many_at_once_and_planning() {
    let api = Api::start().await;
    let one = api.create(json!({"tags": ["Old"]})).await;
    let two = api
        .create(json!({"name": "Menu", "feature_flag_key": "menu"}))
        .await;
    let ids = json!([one["id"], two["id"]]);
    let found = api
        .ok("GET", "experiments/matching_ids/", Value::Null)
        .await;
    assert_eq!(found, json!({"ids": ids, "total": 2}));
    let path = "experiments/matching_ids?search=menu&status=draft";
    let found = api.ok("GET", path, Value::Null).await;
    assert_eq!(found["ids"], json!([two["id"]]));

    let bulk = "experiments/bulk_update_tags/";
    let add = json!({"ids": [one["id"], two["id"], 999_999_999], "action": "add",
        "tags": ["Shop", "shop "]});
    let changed = api.ok("POST", bulk, add).await;
    assert_eq!(changed["updated"][0]["tags"], json!(["old", "shop"]));
    assert_eq!(
        changed["skipped"][0]["reason"],
        "Not found or no edit access"
    );
    let remove = json!({"ids": ids, "action": "remove", "tags": ["old"]});
    api.ok("POST", bulk, remove).await;
    let path = format!("experiments/{}", one["id"]);
    assert_eq!(
        api.ok("GET", &path, Value::Null).await["tags"],
        json!(["shop"])
    );
    let nothing = json!({"ids": ids, "action": "add", "tags": []});
    api.refused("POST", bulk, nothing, "must not be empty")
        .await;
    let nobody = json!({"ids": [], "action": "set", "tags": []});
    api.refused("POST", bulk, nobody, "ids").await;

    api.ok("POST", &format!("{path}/launch"), Value::Null).await;
    let stats = api.ok("GET", "experiments/stats/", Value::Null).await;
    assert_eq!(
        stats,
        json!({"launched_last_30d": 1, "launched_previous_30d": 0, "percent_change": 100.0,
            "active_experiments": 1, "completed_last_30d": 0})
    );
    let plan = json!({"metric_type": "funnel", "baseline_value": 0.1,
        "minimum_detectable_effect": 20, "exposure_rate_per_day": 1000});
    let estimate = api
        .ok("POST", "experiments/calculate_running_time/", plan)
        .await;
    assert_eq!(
        (
            &estimate["recommended_sample_size"],
            &estimate["recommended_running_time_days"]
        ),
        (&json!(7200), &json!(8))
    );

    let auth = Some(api.auth());
    let other = |rest: &str| format!("/api/projects/{}/experiments/{rest}", api.second.id);
    let found = api
        .send(auth.as_deref(), "GET", &other("matching_ids"), Value::Null)
        .await;
    assert_eq!(found.1["total"], 0);
    let steal = json!({"ids": ids, "action": "set", "tags": ["mine"]});
    let stolen = api
        .send(auth.as_deref(), "POST", &other("bulk_update_tags"), steal)
        .await;
    assert_eq!(stolen.1["updated"], json!([]));
    let reader = format!("Test {} member readonly", api.team.id);
    let path = format!("/api/projects/{}/{bulk}", api.team.id);
    let change = json!({"ids": ids, "action": "set", "tags": []});
    assert_eq!(api.send(Some(&reader), "POST", &path, change).await.0, 403);
}

async fn job(api: &Api, kind: &str, payload: Value) -> Result<(), app_core::jobs::JobError> {
    let handlers = app_experiments::jobs();
    let handler = handlers
        .iter()
        .find(|handler| handler.kind() == kind)
        .unwrap();
    handler
        .run(
            &api.context,
            payload,
            tokio_util::sync::CancellationToken::new(),
        )
        .await
}

#[tokio::test]
async fn results_day_by_day() {
    let api = Api::start().await;
    let (made, first) = with_events(&api).await;
    let id = &made["id"];
    let path = format!("experiments/{id}");
    let shared = json!({"name": "Shared", "query": mean(event("visit"))});
    let shared = api.ok("POST", "experiment_saved_metrics", shared).await;
    let broken = json!({"kind": "EventsNode", "event": "x", "math": "hogql",
        "math_hogql": "sum(properties.a) / count()"});
    let change = json!({"metrics": [mean(sum("buy", "price")), mean(broken)],
        "allow_unknown_events": true, "saved_metrics_ids": [{"id": shared["id"]}]});
    let made = api.ok("PATCH", &path, change).await;
    let metric = &made["metrics"][0]["uuid"];
    let series = |metric: &Value| {
        let metric = metric.as_str().unwrap();
        format!("{path}/timeseries_results/?metric_uuid={metric}")
    };
    let none = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(none["status"], "pending");
    assert_eq!(none["timeseries"].as_object().unwrap().len(), 21);

    // The job stores the last whole day of all metrics, once.
    for _ in 0..2 {
        job(&api, "experiment_results_daily", json!({})).await.ok();
    }
    let one = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(one["status"], "partial");
    let days = one["configuration_by_day"].as_object().unwrap();
    assert_eq!(days.len(), 1);
    let day = days.keys().next().unwrap();
    assert_eq!(
        counts(&one["timeseries"][day]),
        numbers([60, 600, 18_000, 60, 900, 27_000])
    );
    let wrong = api
        .ok("GET", &series(&made["metrics"][1]["uuid"]), Value::Null)
        .await;
    assert_eq!(wrong["status"], "failed");
    let error = wrong["errors"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert!(error.as_str().unwrap().contains("single aggregation"));
    let health = api.ok("GET", &format!("{path}/health/"), Value::Null).await;
    let codes: Vec<&str> = health["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        ["metric_event_not_ingested", "metric_calculation_failed"]
    );

    // What a metric was before the move from PostHog stays with it, and changes no result.
    let before = json!({"kind": "ExperimentTrendsQuery", "count_query": {"series": []}});
    let mut metrics = made["metrics"].clone();
    metrics[0]["converted_from"] = before.clone();
    api.ok("PATCH", &path, json!({"metrics": metrics})).await;
    metrics[0]["name"] = "Sales".into();
    metrics.as_array_mut().unwrap().reverse();
    let renamed = api.ok("PATCH", &path, json!({"metrics": metrics})).await;
    assert_eq!(renamed["metrics"][1]["converted_from"], before);
    assert_eq!(renamed["is_legacy"], false);
    let named = json!({"name": "Renamed", "description": "x"});
    let path_of_shared = format!("experiment_saved_metrics/{}", shared["id"]);
    let mut query = shared["query"].clone();
    query["converted_from"] = before.clone();
    api.ok("PATCH", &path_of_shared, json!({"query": query}))
        .await;
    let renamed = api.ok("PATCH", &path_of_shared, named).await;
    assert_eq!(renamed["query"]["converted_from"], before);
    let same = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(same["timeseries"], one["timeseries"]);
    api.ok("PATCH", &path, json!({"metrics": made["metrics"]}))
        .await;

    // All days, when somebody asks for them. The first purchases are for 10 each.
    let ask = json!({"metric": {"uuid": metric}});
    let recalculate = format!("{path}/recalculate_timeseries/");
    let (status, run) = api.call("POST", &recalculate, ask.clone()).await;
    assert_eq!((status, &run["status"]), (201, &json!("pending")));
    let (status, same) = api.call("POST", &recalculate, ask.clone()).await;
    assert_eq!((status, &same["id"]), (200, &run["id"]));
    let waiting = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(waiting["recalculation_status"], "pending");
    let payload = json!({"run": run["id"]});
    job(&api, "experiment_results_fill", payload.clone())
        .await
        .unwrap();
    let all = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(all["status"], "completed", "{all}");
    assert!(all["recalculation_status"].is_null());
    let on = |days: i64| {
        let day = (first + Duration::days(days)).date_naive().to_string();
        all["timeseries"][&day]["baseline"]["sum"].clone()
    };
    assert_eq!(on(-1), 0);
    assert_eq!(on(4), 600);

    // With other settings the days are others too.
    let config = json!({"stats_config": {"method": "frequentist"}});
    api.ok("PATCH", &path, config).await;
    let changed = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(changed["status"], "pending");
    let (_, run) = api.call("POST", &recalculate, ask).await;
    api.ok("PATCH", &path, json!({"only_count_matured_users": true}))
        .await;
    job(&api, "experiment_results_fill", json!({"run": run["id"]}))
        .await
        .unwrap();
    let canceled = api.ok("GET", &series(metric), Value::Null).await;
    assert_eq!(
        (&canceled["status"], &canceled["recalculation_status"]),
        (&json!("pending"), &Value::Null)
    );

    api.refused(
        "GET",
        &format!("{path}/timeseries_results"),
        Value::Null,
        "required",
    )
    .await;
    let unknown = json!({"metric": {"uuid": "nothing"}});
    api.refused("POST", &recalculate, unknown, "not on the experiment")
        .await;
    for rest in ["health", "timeseries_results?metric_uuid=x"] {
        let other = format!("/api/projects/{}/{path}/{rest}", api.second.id);
        let found = api
            .send(Some(&api.auth()), "GET", &other, Value::Null)
            .await;
        assert_eq!(found.0, 404, "{rest}");
    }
}

#[tokio::test]
async fn frozen() {
    let api = Api::start().await;
    let (made, _) = with_events(&api).await;
    let path = format!("experiments/{}", made["id"]);
    let freeze = format!("{path}/freeze_exposure/");
    assert_eq!(made["can_freeze_exposure"], true);
    api.refused("POST", &freeze, Value::Null, "no person profile")
        .await;
    // 120 in both variants, one in several, and one of the team.
    let people = (0..120_u32).chain([500, 503]);
    let people: Vec<Uuid> = people
        .map(|person| Uuid::from_u128(0xaaaa << 64 | u128::from(person)))
        .collect();
    sqlx::query("INSERT INTO persons (team_id, uuid, created_at) SELECT $1, *, now() FROM unnest($2::uuid[])")
        .bind(api.team.id)
        .bind(&people)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let frozen = api.ok("POST", &freeze, Value::Null).await;
    assert_eq!(frozen["status"], "exposure_frozen");
    let group = &frozen["feature_flag"]["filters"]["groups"][0];
    let cohort = &group["exposure_frozen_cohort"];
    assert_eq!(group["exposure_frozen"], true);
    assert_eq!(
        group["properties"][0],
        json!({"key": "id", "type": "cohort", "value": cohort, "operator": "in"})
    );
    let members = "SELECT count(*) FROM static_cohort_members WHERE cohort_id = $1";
    let members: i64 = sqlx::query_scalar(members)
        .bind(cohort.as_i64())
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert_eq!(members, 122);
    api.refused("POST", &freeze, Value::Null, "already frozen")
        .await;
    for (status, count) in [("exposure_frozen", 1), ("running", 0)] {
        let list = format!("experiments?status={status}");
        assert_eq!(api.ok("GET", &list, Value::Null).await["count"], count);
    }

    let open = api
        .ok("POST", &format!("{path}/unfreeze_exposure"), Value::Null)
        .await;
    assert_eq!(open["status"], "running");
    let group = &open["feature_flag"]["filters"]["groups"][0];
    assert_eq!(group["properties"], json!([]));
    assert!(group.get("exposure_frozen").is_none() && group.get("description").is_none());
    let is_gone: bool =
        sqlx::query_scalar("SELECT deleted_at IS NOT NULL FROM cohorts WHERE id = $1")
            .bind(cohort.as_i64())
            .fetch_one(&api.context.postgres)
            .await
            .unwrap();
    assert!(is_gone);
    api.refused(
        "POST",
        &format!("{path}/unfreeze_exposure"),
        Value::Null,
        "not frozen",
    )
    .await;

    // A new start is for everybody.
    api.ok("POST", &freeze, Value::Null).await;
    let draft = api.ok("POST", &format!("{path}/reset"), Value::Null).await;
    assert_eq!(
        draft["feature_flag"]["filters"]["groups"][0]["properties"],
        json!([])
    );
    api.refused("POST", &freeze, Value::Null, "not been launched")
        .await;
}

#[tokio::test]
async fn sdks_know_experiments() {
    let api = Api::start().await;
    let made = api.create(json!({"type": "web"})).await;
    let changes = json!({"control": {"rollout_percentage": 1},
        "test": {"rollout_percentage": 99, "transforms": [{"selector": "h1", "css": "color: red"}]},
        "gone": {}});
    sqlx::query("UPDATE experiments SET variants = $2 WHERE id = $1")
        .bind(made["id"].as_i64())
        .bind(&changes)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    api.ok(
        "POST",
        &format!("experiments/{}/launch", made["id"]),
        Value::Null,
    )
    .await;
    let list = format!("/api/web_experiments/?token={}", api.team.api_token);
    let (_, found) = api.send(None, "GET", &list, Value::Null).await;
    let found = &found["experiments"][0];
    assert_eq!(found["feature_flag_key"], "button");
    assert_eq!(
        found["variants"],
        json!({"control": {"rollout_percentage": 50}, "test": {"rollout_percentage": 50,
            "transforms": [{"selector": "h1", "css": "color: red"}]}})
    );
    let other = format!("/api/web_experiments/?token={}", api.second.api_token);
    let (_, none) = api.send(None, "GET", &other, Value::Null).await;
    assert_eq!(none["experiments"], json!([]));

    let ask = json!({"api_key": api.team.api_token, "distinct_id": "ann"});
    let knows = async || {
        let (_, answer) = api.send(None, "POST", "/flags/?v=2", ask.clone()).await;
        answer["flags"]["button"]["metadata"]["has_experiment"].clone()
    };
    assert_eq!(knows().await, true);
    let copy = json!({"feature_flag_key": "other"});
    let copy = api
        .ok(
            "POST",
            &format!("experiments/{}/duplicate", made["id"]),
            copy,
        )
        .await;
    let (_, both) = api.send(None, "GET", &list, Value::Null).await;
    assert_eq!(both["experiments"][0]["id"], copy["id"]);
    assert!(both["experiments"][0]["variants"]["test"]["transforms"].is_array());
    let delete = json!({"deleted": true});
    api.ok("PATCH", &format!("experiments/{}", made["id"]), delete)
        .await;
    assert_eq!(knows().await, false);
}

#[tokio::test]
async fn two_changes_at_once() {
    let api = Api::start().await;
    let shared = json!({"name": "S", "query": mean(event("visit"))});
    let shared = api.ok("POST", "experiment_saved_metrics", shared).await;
    let made = api
        .create(json!({"metrics": [mean(event("buy")), mean(event("load"))]}))
        .await;
    let path = format!("experiments/{}", made["id"]);
    let mut original = made.clone();
    original["saved_metrics_ids"] = json!([]);
    let change = |fields: Value| {
        let mut change = json!({"version": made["version"], "original_experiment": original,
            "allow_unknown_events": true});
        for (key, value) in fields.as_object().unwrap() {
            change[key] = value.clone();
        }
        change
    };
    // Somebody changes the description and the first metric.
    let mut first = made["metrics"].clone();
    first[0]["goal"] = "decrease".into();
    let theirs = json!({"description": "Theirs", "metrics": first, "allow_unknown_events": true});
    api.ok("PATCH", &path, theirs).await;

    // I change the name and the second one, and send the old description too.
    let mut second = made["metrics"].clone();
    second[1]["goal"] = "decrease".into();
    let mine = json!({"name": "Mine", "description": made["description"], "metrics": second,
        "saved_metrics_ids": [{"id": shared["id"], "metadata": {"type": "secondary"}}]});
    let both = api.ok("PATCH", &path, change(mine)).await;
    assert_eq!(
        (&both["name"], &both["description"]),
        (&json!("Mine"), &json!("Theirs"))
    );
    assert_eq!(both["metrics"][0]["goal"], "decrease");
    assert_eq!(both["metrics"][1]["goal"], "decrease");
    assert_eq!(both["saved_metrics"][0]["metadata"]["type"], "secondary");

    // What both changed is refused, and says what it is.
    let (status, clash) = api
        .call("PATCH", &path, change(json!({"description": "Mine"})))
        .await;
    assert_eq!(
        (status, &clash["conflicting_fields"]),
        (409, &json!(["description"]))
    );
    assert_eq!(clash["current_version"], both["version"]);
    second[0]["name"] = "Other".into();
    let (status, clash) = api
        .call("PATCH", &path, change(json!({"metrics": second})))
        .await;
    assert_eq!(status, 409);
    assert_eq!(
        clash["conflicting_metric_uuids"],
        json!([made["metrics"][0]["uuid"]])
    );
    let blind = json!({"name": "X", "version": made["version"]});
    let (status, clash) = api.call("PATCH", &path, blind).await;
    assert_eq!(status, 409);
    assert!(clash.get("conflicting_fields").is_none());
}

/// The numbers come from PostHog's own function for funnels, for the same events.
#[tokio::test]
async fn an_event_counts_for_one_step() {
    let cases: Value = serde_json::from_str(include_str!("funnels.json")).unwrap();
    let api = Api::start().await;
    let start = Utc::now() - Duration::days(5);
    let made = api.create(json!({"start_date": start.to_rfc3339()})).await;
    // Here the event that shows the variant can be a step as well.
    let criteria = json!({"exposure_config": {"kind": "ExperimentEventExposureConfig",
        "event": "a", "properties": []}});
    let own = json!({"name": "Own", "feature_flag_key": "button", "exposure_criteria": criteria,
        "start_date": start.to_rfc3339()});
    let own = api.create(own).await;
    let at = |minutes: i64| start + Duration::hours(1) + Duration::minutes(minutes);
    let mut rows = Vec::new();
    for (person, events) in cases["people"].as_array().unwrap().iter().enumerate() {
        let person = person as u32;
        let shown = json!({"$feature_flag": "button", "$feature_flag_response": "control"});
        rows.push(api.event(person, "$feature_flag_called", at(0), shown));
        for event in events.as_array().unwrap() {
            let time = at(event[1].as_i64().unwrap());
            rows.push(api.event(
                person,
                event[0].as_str().unwrap(),
                time,
                json!({"$feature/button": "control"}),
            ));
        }
    }
    api.insert(&rows).await;
    for case in cases["funnels"].as_array().unwrap() {
        let steps = case["steps"].as_array().unwrap().iter();
        let steps: Vec<Value> = steps
            .map(|name| json!({"kind": "EventsNode", "event": name}))
            .collect();
        let mut metric = json!({"metric_type": "funnel", "series": steps,
            "funnel_order_type": case["order"]});
        if case["window"].is_number() {
            metric["conversion_window"] = case["window"].clone();
            metric["conversion_window_unit"] = "hour".into();
        }
        let experiment = if case["exposure"].is_null() {
            &made
        } else {
            &own
        };
        let answer = api.result(&experiment["id"], metric).await;
        assert_eq!(
            answer["baseline"]["number_of_samples"], case["people"],
            "{case}"
        );
        assert_eq!(
            answer["baseline"]["step_counts"], case["step_counts"],
            "{case}"
        );
    }
}

/// They came from PostHog, which made them before it had others.
#[tokio::test]
async fn metrics_of_older_versions() {
    let api = Api::start().await;
    let made = api.create(json!({"metrics": [mean(event("buy"))]})).await;
    assert_eq!(made["is_legacy"], false);
    let path = format!("experiments/{}", made["id"]);
    let trends = json!({"kind": "ExperimentTrendsQuery", "uuid": "old-1", "name": "Views",
        "count_query": {"kind": "TrendsQuery", "series": [{"kind": "EventsNode", "event": "x"}]}});
    let funnel = json!({"kind": "ExperimentFunnelsQuery", "uuid": "old-2",
        "funnels_query": {"kind": "FunnelsQuery", "series": [{"kind": "EventsNode", "event": "x"}]}});
    let old = json!([trends, funnel]);
    sqlx::query("UPDATE experiments SET metrics = $2 WHERE id = $1")
        .bind(made["id"].as_i64())
        .bind(&old)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let shown = api.ok("GET", &path, Value::Null).await;
    assert_eq!(
        (&shown["is_legacy"], &shown["metrics"]),
        (&json!(true), &old)
    );

    // Beside them others can change, and each can be removed. But there are no new ones.
    let new = mean(event("buy"));
    let more = api
        .ok(
            "PATCH",
            &path,
            json!({"metrics": [trends, funnel, new], "allow_unknown_events": true}),
        )
        .await;
    assert_eq!(more["metrics"].as_array().unwrap().len(), 3);
    let less = api.ok("PATCH", &path, json!({"metrics": [funnel]})).await;
    assert_eq!(less["metrics"], json!([funnel]));
    let refused = json!({"metrics": [funnel, trends]});
    api.refused("PATCH", &path, refused, "legacy metric kind")
        .await;
    api.refused(
        "POST",
        &format!("{path}/duplicate/"),
        json!({}),
        "older version",
    )
    .await;

    api.ok("POST", &format!("{path}/launch"), Value::Null).await;
    let query = json!({"kind": "ExperimentQuery", "experiment_id": made["id"], "metric": funnel});
    let (status, answer) = api.query(query).await;
    assert_eq!(status, 400, "{answer}");

    let none = api.ok("PATCH", &path, json!({"metrics": []})).await;
    assert_eq!(none["is_legacy"], false);
    let shared = json!({"name": "Shared", "query": mean(event("buy"))});
    let shared = api.ok("POST", "experiment_saved_metrics/", shared).await;
    sqlx::query("UPDATE experiment_saved_metrics SET query = $2 WHERE id = $1")
        .bind(shared["id"].as_i64())
        .bind(&trends)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let links =
        json!({"saved_metrics_ids": [{"id": shared["id"], "metadata": {"type": "primary"}}]});
    assert_eq!(api.ok("PATCH", &path, links).await["is_legacy"], true);
    let replaced = format!("experiment_saved_metrics/{}", shared["id"]);
    api.ok("PATCH", &replaced, json!({"query": mean(event("buy"))}))
        .await;
    let shown = api.ok("GET", &path, Value::Null).await;
    assert_eq!(shown["is_legacy"], false);
}

#[tokio::test]
async fn tags_defaults_and_messages() {
    let mut api = Api::start().await;
    let first = api
        .create(json!({"name": "First", "feature_flag_key": "first", "tags": ["Web", "old"]}))
        .await;
    api.create(json!({"name": "Second", "feature_flag_key": "second"}))
        .await;
    let encoded = |tags: &str| {
        let tags = tags.replace('"', "%22").replace('[', "%5B");
        tags.replace(']', "%5D")
    };
    for (query, name) in [
        ("tags=[\"web\"]", "First"),
        ("excluded_tags=[\"web\"]", "Second"),
    ] {
        let query = encoded(query);
        let list = api
            .ok("GET", &format!("experiments?{query}"), Value::Null)
            .await;
        assert_eq!(
            (&list["count"], &list["results"][0]["name"]),
            (&json!(1), &json!(name))
        );
        let ids = format!("experiments/matching_ids?{query}");
        assert_eq!(api.ok("GET", &ids, Value::Null).await["total"], 1);
    }
    api.refused("GET", "experiments?tags=web", Value::Null, "JSON list")
        .await;

    let path = format!("experiments/{}", first["id"]);
    let changed = api
        .ok("PATCH", &path, json!({"notify_user_ids": [1, 1]}))
        .await;
    assert_eq!(changed["notify_user_ids"], json!([1]));
    let stranger = json!({"notify_user_ids": [999_999_999]});
    api.refused("PATCH", &path, stranger, "who can see the project")
        .await;

    // What the project says about new experiments.
    api.team.settings = json!({
        "default_experiment_confidence_level": 0.9, "default_only_count_matured_users": true,
    });
    let teams = [&api.team, &api.second, &api.foreign].map(|team| Arc::new(team.clone()));
    let teams = FakeTeams(teams.into());
    api.context.auth = Arc::new(FakeAuth(teams.clone()));
    api.context.teams = Arc::new(teams);
    api.router = app_experiments::routes()
        .split_for_parts()
        .0
        .with_state(api.context.clone());
    let third = api.create(json!({"feature_flag_key": "third"})).await;
    assert_eq!(third["stats_config"]["bayesian"]["ci_level"], 0.9);
    assert_eq!(third["stats_config"]["frequentist"]["alpha"], 0.1);
    assert_eq!(third["only_count_matured_users"], true);
    let own = json!({"feature_flag_key": "fourth", "only_count_matured_users": false,
        "stats_config": {"bayesian": {"ci_level": 0.99}}});
    let fourth = api.create(own).await;
    assert_eq!(fourth["stats_config"]["bayesian"]["ci_level"], 0.99);
    assert_eq!(fourth["only_count_matured_users"], false);
}

/// What one variant did more than the other, with the recordings that there are.
#[tokio::test]
async fn sessions_worth_watching() {
    let api = Api::start().await;
    let (made, first) = with_events(&api).await;
    let at = first + Duration::hours(3);
    let shared: Vec<_> = (60..90_u32)
        .map(|person| api.event(person, "share", at, json!({})))
        .collect();
    api.insert(&shared).await;
    let blocks: Vec<String> = ["s60", "s61", "s2"]
        .iter()
        .map(|session| {
            let time = at.timestamp_millis();
            json!({"team_id": api.team.id.0, "session_id": session, "block_id": Uuid::new_v4(),
                "window_id": "w", "distinct_id": "d", "first_timestamp": time,
                "last_timestamp": time + 1000, "event_count": 1, "version": 1,
                "expires_at": (Utc::now() + Duration::days(9)).timestamp()})
            .to_string()
        })
        .collect();
    api.context
        .clickhouse
        .statement("INSERT INTO replay_blocks FORMAT JSONEachRow")
        .insert(blocks.join("\n").into(), None)
        .await
        .unwrap();
    let path = format!("experiments/{}/session_event_deltas", made["id"]);
    let answer = api.ok("POST", &path, Value::Null).await;
    let cards = answer["cards"].as_array().unwrap();
    // Both variants bought nearly as often.
    assert_eq!(cards.len(), 1, "{answer}");
    let card = &cards[0];
    assert_eq!(
        (&card["event"], &card["variant"], &card["strength"]),
        (&json!("share"), &json!("test"), &json!("only"))
    );
    assert_eq!(card["session_ids"], json!(["s61", "s60"]));
    assert_eq!(answer["multiple_variant_persons"], 1);
    assert_eq!(answer["variants"][1]["persons"], 60);
    assert_eq!(
        (&answer["too_early"], &answer["empty_reason"]),
        (&json!(false), &Value::Null)
    );
    let draft = api.create(json!({"feature_flag_key": "later"})).await;
    let path = format!("experiments/{}/session_event_deltas", draft["id"]);
    api.refused("POST", &path, Value::Null, "not been launched")
        .await;
}
