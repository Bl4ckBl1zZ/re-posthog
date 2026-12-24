//! The management API, the results, and what SDKs get, against the lane's databases.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing::{self, FakeTeams, MemoryPersons};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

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
        let team = Team {
            settings: json!({"surveys_opt_in": true}),
            ..testing::new_team(&context).await
        };
        let second = testing::new_team(&context).await;
        let foreign = testing::new_team(&context).await;
        let teams = vec![team.clone(), second.clone(), foreign.clone()];
        let mut context = testing::context_with(teams.clone());
        // Property filters go through the real engine.
        let database = Database {
            read: context.clickhouse_read.clone(),
            control: context.clickhouse.clone(),
        };
        let teams = Arc::new(FakeTeams(teams.into_iter().map(Arc::new).collect()));
        let persons = Arc::new(MemoryPersons::default());
        let postgres = context.postgres.clone();
        context.query = Arc::new(Engine::new(postgres, database, teams, persons, 1 << 20));
        let router = app_surveys::routes().merge(app_flags::routes());
        Self {
            router: router.split_for_parts().0.with_state(context.clone()),
            context,
            team,
            second,
            foreign,
        }
    }

    async fn raw(&self, auth: Option<&str>, method: &str, path: &str, body: &str) -> (u16, String) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let request = request.body(Body::from(body.to_owned())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/projects/{}/surveys{rest}", self.team.id)
    }

    async fn call(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        let auth = format!("Test {},{}", self.team.id, self.second.id);
        let (status, body) = self
            .raw(Some(&auth), method, &self.path(rest), &body.to_string())
            .await;
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    async fn ok(&self, method: &str, rest: &str, body: Value) -> Value {
        let (status, body) = self.call(method, rest, body).await;
        assert!(status < 300, "{method} {rest}: {status} {body}");
        body
    }

    async fn create(&self, survey: Value) -> (String, Value) {
        let survey = self.ok("POST", "/", survey).await;
        (format!("/{}", survey["id"].as_str().unwrap()), survey)
    }

    /// The error, whose field must be `attr`.
    async fn refused(&self, method: &str, rest: &str, body: Value, attr: &str) -> String {
        let (status, answer) = self.call(method, rest, body.clone()).await;
        assert_eq!(status, 400, "{body}: {answer}");
        assert_eq!(answer["attr"], attr, "{body}: {answer}");
        answer["detail"].as_str().unwrap().to_owned()
    }

    async fn for_sdk(&self, team: &Team) -> Vec<Value> {
        let path = format!("/api/surveys/?token={}", team.api_token);
        let (status, body) = self.raw(None, "GET", &path, "").await;
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        body["surveys"].as_array().unwrap().clone()
    }

    async fn sees(&self, key: &Value, properties: Value) -> bool {
        let body = json!({"token": self.team.api_token, "distinct_id": "somebody",
            "person_properties": properties});
        let (status, body) = self
            .raw(None, "POST", "/flags/?v=2", &body.to_string())
            .await;
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).unwrap();
        body["flags"][key.as_str().unwrap()]["enabled"] == true
    }

    async fn events(&self, events: &[Value]) {
        let rows: Vec<String> = events
            .iter()
            .map(|event| {
                let mut row = json!({
                    "team_id": self.team.id, "uuid": Uuid::now_v7(), "distinct_id": "d",
                    "timestamp": chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.6f").to_string(),
                    "person_id": Uuid::from_u128(1), "version": 1,
                });
                for (name, value) in event.as_object().unwrap() {
                    row[name] = value.clone();
                }
                row["properties"] = row["properties"].to_string().into();
                row.to_string()
            })
            .collect();
        let insert = "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, \
                      person_id, properties, version) FORMAT JSONEachRow";
        let insert = self.context.clickhouse.statement(insert);
        insert.insert(rows.join("\n").into(), None).await.unwrap();
    }

    async fn upkeep(&self) {
        let [job] = &app_surveys::jobs()[..] else {
            panic!("one job")
        };
        // Surveys of other tests may fail, since this context does not know their teams.
        job.run(&self.context, json!({}), CancellationToken::new())
            .await
            .unwrap();
    }
}

fn survey(name: &str) -> Value {
    json!({
        "name": name, "type": "popover", "description": "secret note",
        "questions": [
            {"id": "q1", "type": "rating", "question": "How likely?", "scale": 10,
             "display": "number", "isNpsQuestion": true,
             "branching": {"type": "response_based", "responseValues": {"promoters": "end", "detractors": 1}}},
            {"id": "q2", "type": "multiple_choice", "question": "Which?",
             "choices": ["Red", "Blue"], "hasOpenChoice": true,
             "translations": {"es-MX": {"question": "¿Cuál?", "choices": ["Rojo", "Azul"]}}},
            {"id": "q3", "type": "open", "question": "Why?"},
        ],
    })
}

#[tokio::test]
async fn what_sdks_get() {
    let api = Api::start().await;
    let action: i64 = sqlx::query_scalar(
        "INSERT INTO actions (project_id, name, steps) VALUES ($1, 'Buy', '[{\"event\": \"buy\"}]') RETURNING id",
    )
    .bind(api.team.project_id)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    let flag: i64 = sqlx::query_scalar(
        "INSERT INTO feature_flags (team_id, key) VALUES ($1, 'beta') RETURNING id",
    )
    .bind(api.team.id)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    let mut wanted = survey("NPS");
    wanted["linked_flag_id"] = flag.into();
    wanted["translations"] = json!({"es": {"name": "Hola", "description": "note",
        "thankYouMessageHeader": "Gracias"}});
    wanted["appearance"] = json!({"position": "bottom-right", "thankYouMessageHeader": "Thanks"});
    wanted["conditions"] = json!({"url": "/pricing", "urlMatchType": "icontains",
        "seenSurveyWaitPeriodInDays": 7, "events": {"values": [{"name": "paid"}]},
        "actions": {"values": [{"id": action, "name": "old name"}]}});
    wanted["targeting_flag_filters"] = json!({"groups": [{"rollout_percentage": 100, "properties":
        [{"key": "plan", "value": ["pro"], "operator": "exact", "type": "person"}]}]});
    let (path, created) = api.create(wanted).await;
    assert_eq!(created["start_date"], Value::Null);
    assert_eq!(created["internal_targeting_flag"]["active"], false);
    assert_eq!(api.for_sdk(&api.team).await, Vec::<Value>::new(), "a draft");

    let launched = api.ok("POST", &format!("{path}/launch/"), json!({})).await;
    let surveys = api.for_sdk(&api.team).await;
    let internal = &created["internal_targeting_flag"]["key"];
    let targeting = &created["targeting_flag"]["key"];
    assert!(targeting.as_str().unwrap().starts_with("survey-targeting-"));
    let expected = json!([{
        "id": created["id"], "name": "NPS", "type": "popover",
        "linked_flag_key": "beta", "targeting_flag_key": targeting,
        "internal_targeting_flag_key": internal,
        "questions": [
            {"id": "q1", "type": "rating", "question": "How likely?", "scale": 10,
             "display": "number",
             "branching": {"type": "response_based", "responseValues": {"promoters": "end", "detractors": 1}}},
            {"id": "q2", "type": "multiple_choice", "question": "Which?",
             "choices": ["Red", "Blue"], "hasOpenChoice": true,
             "translations": {"es-mx": {"question": "¿Cuál?", "choices": ["Rojo", "Azul"]}}},
            {"id": "q3", "type": "open", "question": "Why?"},
        ],
        "conditions": {"url": "/pricing", "urlMatchType": "icontains",
            "seenSurveyWaitPeriodInDays": 7, "events": {"values": [{"name": "paid"}]},
            "actions": {"values": [{"id": action, "name": "Buy", "steps": [{"event": "buy"}]}]}},
        "appearance": {"displayThankYouMessage": true, "thankYouMessageHeader": "Thanks",
            "position": "right"},
        "start_date": launched["start_date"], "end_date": null,
        "current_iteration": null, "current_iteration_start_date": null,
        "schedule": "once", "enable_partial_responses": false,
        "translations": {"es": {"name": "Hola", "thankYouMessageHeader": "Gracias"}},
    }]);
    assert_eq!(json!(surveys), expected);

    // The remote config has the same, if surveys are on for the project.
    for (team, expected) in [(&api.team, expected), (&api.second, json!(false))] {
        let path = format!("/array/{}/config", team.api_token);
        let (_, config) = api.raw(None, "GET", &path, "").await;
        let config: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(config["surveys"], expected);
    }
    assert!(api.for_sdk(&api.second).await.is_empty(), "another project");
    let (status, body) = api
        .raw(None, "GET", "/api/surveys/?token=phc_unknown", "")
        .await;
    assert_eq!((status, body.as_str()), (200, "{\"surveys\":[]}"));

    // The flags say who sees it.
    let id = created["id"].as_str().unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    assert!(api.sees(targeting, json!({"plan": "pro"})).await);
    assert!(!api.sees(targeting, json!({"plan": "free"})).await);
    assert!(api.sees(internal, json!({})).await);
    for seen in [
        json!({format!("$survey_responded/{id}"): true}),
        json!({format!("$survey_dismissed/{id}"): true}),
        json!({"$survey_last_seen_date": now}),
    ] {
        assert!(!api.sees(internal, seen).await);
    }
    assert!(
        api.sees(
            internal,
            json!({"$survey_last_seen_date": "2020-01-01T00:00:00Z"})
        )
        .await
    );

    // They are no flags of the user.
    let (_, flags) = api
        .raw(
            Some(&format!("Test {}", api.team.id)),
            "GET",
            &format!("/api/projects/{}/feature_flags/", api.team.id),
            "",
        )
        .await;
    let flags: Value = serde_json::from_str(&flags).unwrap();
    assert_eq!(
        (&flags["count"], &flags["results"][0]["key"]),
        (&json!(1), &json!("beta"))
    );
}

#[tokio::test]
async fn from_launch_to_archive() {
    let api = Api::start().await;
    let (path, created) = api.create(survey("Life")).await;
    let internal = &created["internal_targeting_flag"]["key"];
    api.refused("POST", &format!("{path}/stop/"), json!({}), "end_date")
        .await;
    let launched = api.ok("POST", &format!("{path}/launch/"), json!({})).await;
    let again = api.ok("POST", &format!("{path}/launch/"), json!({})).await;
    assert_eq!(launched["start_date"], again["start_date"]);
    assert!(api.sees(internal, json!({})).await);

    let stopped = api.ok("POST", &format!("{path}/stop/"), json!({})).await;
    assert_eq!(stopped["internal_targeting_flag"]["active"], false);
    assert!(!api.sees(internal, json!({})).await);
    assert!(api.for_sdk(&api.team).await.is_empty());
    api.refused("POST", &format!("{path}/launch/"), json!({}), "start_date")
        .await;

    let resumed = api
        .ok("PATCH", &format!("{path}/"), json!({"end_date": null}))
        .await;
    assert_eq!(resumed["start_date"], launched["start_date"]);
    assert!(api.sees(internal, json!({})).await);
    assert_eq!(api.for_sdk(&api.team).await.len(), 1);

    api.ok("PATCH", &path, json!({"archived": true})).await;
    assert!(api.for_sdk(&api.team).await.is_empty());
    assert_eq!(
        api.ok("GET", "/?archived=false", json!(null)).await["count"],
        0
    );
    assert_eq!(
        api.ok("GET", "/?search=LIF&status=running", json!(null))
            .await["count"],
        1
    );

    let log = api
        .ok("GET", &format!("{path}/activity/"), json!(null))
        .await;
    let actions: Vec<&Value> = log["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| &entry["activity"])
        .collect();
    assert_eq!(
        actions,
        ["updated", "resumed", "stopped", "launched", "created"]
    );

    let (status, _) = api.call("DELETE", &path, json!(null)).await;
    assert_eq!(status, 204);
    assert_eq!(api.call("GET", &path, json!(null)).await.0, 404);
    let left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM feature_flags WHERE team_id = $1 AND deleted_at IS NULL",
    )
    .bind(api.team.id)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_deleted_one_comes_back() {
    let api = Api::start().await;
    let mut wanted = survey("Gone");
    wanted["targeting_flag_filters"] = json!({"groups": [{"rollout_percentage": 30}]});
    let (path, created) = api.create(wanted).await;
    api.ok("POST", &format!("{path}/launch/"), json!({})).await;
    assert_eq!(api.for_sdk(&api.team).await.len(), 1);
    assert_eq!(api.call("DELETE", &path, json!(null)).await.0, 204);
    assert!(api.for_sdk(&api.team).await.is_empty());
    assert_eq!(api.ok("GET", "/", json!(null)).await["count"], 0);
    let labels = api.ok("GET", "/question_labels/", json!(null)).await;
    assert_eq!(labels["labels"], json!([]));

    // Its name was free, and somebody took it.
    api.create(survey("Gone")).await;
    let restore = format!("{path}/restore/");
    let back = api.ok("POST", &restore, json!({})).await;
    assert_eq!(back["name"], "Gone (copy)");
    assert_eq!(back["questions"], created["questions"]);
    for flag in ["targeting_flag", "internal_targeting_flag"] {
        assert_eq!(back[flag]["key"], created[flag]["key"]);
        assert_eq!(back[flag]["deleted"], false);
        assert_eq!(back[flag]["active"], false);
    }
    // It ran, and must not be live again without a word.
    assert!(!back["end_date"].is_null());
    assert!(api.for_sdk(&api.team).await.is_empty());
    let again = api.ok("POST", &restore, json!({})).await;
    assert_eq!(again["name"], "Gone (copy)");
    api.ok("PATCH", &path, json!({"end_date": null})).await;
    assert_eq!(api.for_sdk(&api.team).await.len(), 1);
}

#[tokio::test]
async fn copies() {
    let api = Api::start().await;
    let mut wanted = survey("Copy me");
    wanted["targeting_flag_filters"] = json!({"groups": [{"rollout_percentage": 30}]});
    wanted["conditions"] = json!({"url": "/a", "events": {"values": [{"name": "paid"}]}});
    let (path, original) = api.create(wanted).await;
    let targets = json!({"target_team_ids": [api.team.id, api.second.id]});
    let copies = api
        .ok("POST", &format!("{path}/duplicate_to_projects/"), targets)
        .await;
    assert_eq!(copies["count"], 2);
    let near = &copies["created_surveys"][0];
    assert_eq!(near["name"], "Copy me (copy)");
    let copy = api
        .ok(
            "GET",
            &format!("/{}", near["survey_id"].as_str().unwrap()),
            json!(null),
        )
        .await;
    assert_eq!(copy["conditions"], original["conditions"]);
    assert_eq!(
        copy["targeting_flag"]["filters"],
        original["targeting_flag"]["filters"]
    );
    assert_ne!(
        copy["targeting_flag"]["id"],
        original["targeting_flag"]["id"]
    );
    assert_ne!(copy["questions"][0]["id"], "q1");

    let far = &copies["created_surveys"][1];
    assert_eq!(far["name"], "Copy me");
    let far = format!(
        "/api/projects/{}/surveys/{}",
        api.second.id,
        far["survey_id"].as_str().unwrap()
    );
    let auth = format!("Test {}", api.second.id);
    let (_, copy) = api.raw(Some(&auth), "GET", &far, "").await;
    let copy: Value = serde_json::from_str(&copy).unwrap();
    assert_eq!(copy["conditions"], json!({"url": "/a"}));
    assert_eq!(copy["targeting_flag"], Value::Null);

    // All or none.
    let targets = json!({"target_team_ids": [api.second.id, api.foreign.id]});
    api.refused(
        "POST",
        &format!("{path}/duplicate_to_projects/"),
        targets,
        "target_team_ids",
    )
    .await;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM surveys WHERE team_id = $1")
        .bind(api.second.id)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn bad_input() {
    let api = Api::start().await;
    let (path, _) = api.create(survey("One")).await;
    for (attr, change) in [
        ("name", json!({"name": " "})),
        ("name", json!({"name": "One"})),
        ("type", json!({"name": "a", "type": "page"})),
        (
            "conditions",
            json!({"name": "a", "type": "external_survey", "conditions": {"url": "/a"}}),
        ),
        (
            "targeting_flag_filters",
            json!({"name": "a", "type": "external_survey",
                "targeting_flag_filters": {"groups": [{"rollout_percentage": 20}]}}),
        ),
        (
            "response_sampling_limit",
            json!({"name": "a", "response_sampling_limit": -1}),
        ),
        (
            "response_sampling_interval_type",
            json!({"name": "a", "response_sampling_limit": 5,
                "response_sampling_interval_type": "year"}),
        ),
        (
            "response_sampling_interval",
            json!({"name": "a", "response_sampling_limit": 5,
                "response_sampling_interval_type": "month", "response_sampling_interval": 13}),
        ),
        (
            "questions",
            json!({"name": "a", "questions": [{"type": "open"}]}),
        ),
        (
            "questions",
            json!({"name": "a", "start_date": "2026-01-01T00:00:00Z"}),
        ),
        (
            "conditions",
            json!({"name": "a", "conditions": {"seenSurveyWaitPeriodInDays": "7"}}),
        ),
        (
            "conditions",
            json!({"name": "a", "conditions": {"urlMatchType": "like"}}),
        ),
        (
            "conditions",
            json!({"name": "a", "conditions": {"actions": {"values": [{"id": 999_999_999}]}}}),
        ),
        (
            "conditions",
            json!({"name": "a", "conditions": {"linkedFlagVariant": "x"}}),
        ),
        (
            "appearance",
            json!({"name": "a", "appearance": {"position": "nowhere"}}),
        ),
        (
            "linked_flag_id",
            json!({"name": "a", "linked_flag_id": 999_999_999}),
        ),
        (
            "targeting_flag_filters",
            json!({"name": "a", "targeting_flag_filters": {"groups": [{}]}}),
        ),
        (
            "targeting_flag_id",
            json!({"name": "a", "targeting_flag_id": 1}),
        ),
        (
            "iteration_frequency_days",
            json!({"name": "a", "schedule": "recurring", "iteration_count": 2}),
        ),
        (
            "iteration_count",
            json!({"name": "a", "schedule": "recurring", "iteration_frequency_days": 2}),
        ),
        (
            "responses_limit",
            json!({"name": "a", "responses_limit": -1}),
        ),
        (
            "translations",
            json!({"name": "a", "translations": {"english": {"name": "x"}}}),
        ),
        (
            "base_language",
            json!({"name": "a", "base_language": "english"}),
        ),
    ] {
        api.refused("POST", "/", change, attr).await;
    }
    api.refused(
        "PATCH",
        &path,
        json!({"base_language": "es-MX"}),
        "base_language",
    )
    .await;
    let shuffle = json!({"appearance": {"shuffleQuestions": true}});
    api.refused("PATCH", &path, shuffle, "appearance").await;
    api.refused(
        "GET",
        &format!("{path}/stats/?date_from=soon"),
        json!(null),
        "date_from",
    )
    .await;
    api.refused(
        "GET",
        &format!("{path}/responses/?score_lte=6"),
        json!(null),
        "question_id",
    )
    .await;
    assert_eq!(api.call("GET", "/not-an-id", json!(null)).await.0, 404);
    // Nothing was left behind, not even a flag.
    assert_eq!(api.ok("GET", "/", json!(null)).await["count"], 1);
    let flags: i64 = sqlx::query_scalar("SELECT count(*) FROM feature_flags WHERE team_id = $1")
        .bind(api.team.id)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert_eq!(flags, 1);
}

#[tokio::test]
async fn no_access() {
    let api = Api::start().await;
    let (path, _) = api.create(survey("Private")).await;
    let id = Uuid::now_v7();
    let paths = [
        ("GET", String::new()),
        ("GET", "/stats".into()),
        ("GET", "/responses_count".into()),
        ("GET", "/question_labels".into()),
        ("GET", "/activity".into()),
        ("GET", path.clone()),
        ("GET", format!("{path}/stats")),
        ("GET", format!("{path}/responses")),
        ("GET", format!("{path}/responses/export")),
        ("GET", format!("{path}/archived-response-uuids")),
        ("GET", format!("{path}/activity")),
        ("POST", String::new()),
        ("PATCH", path.clone()),
        ("DELETE", path.clone()),
        ("POST", format!("{path}/restore")),
        ("POST", format!("{path}/launch")),
        ("POST", format!("{path}/stop")),
        ("POST", format!("{path}/duplicate_to_projects")),
        ("POST", format!("{path}/responses/{id}/archive")),
        ("POST", format!("{path}/responses/{id}/unarchive")),
    ];
    let body = json!({"name": "x", "target_team_ids": [api.team.id]}).to_string();
    let (other, reader) = (
        format!("Test {}", api.foreign.id),
        format!("Test {} readonly", api.team.id),
    );
    for (method, rest) in &paths {
        let ask = async |auth: Option<&str>| api.raw(auth, method, &api.path(rest), &body).await.0;
        assert_eq!(ask(None).await, 401, "{method} {rest}");
        assert_eq!(ask(Some(&other)).await, 404, "{method} {rest}");
        let expected = if *method == "GET" { 200 } else { 403 };
        assert_eq!(ask(Some(&reader)).await, expected, "{method} {rest}");
        // Through a project of one's own, the survey of another cannot be reached.
        if rest.starts_with(&path) && !rest.ends_with("/activity") {
            let through = format!("/api/projects/{}/surveys{rest}", api.foreign.id);
            let (status, _) = api.raw(Some(&other), method, &through, &body).await;
            assert_eq!(status, 404, "{method} {rest}");
        }
    }
    assert_eq!(
        api.call("GET", &path, json!(null)).await.0,
        200,
        "still there"
    );
}

#[tokio::test]
async fn results() {
    let api = Api::start().await;
    let (path, created) = api.create(survey("Results")).await;
    api.ok("POST", &format!("{path}/launch"), json!({})).await;
    let id = created["id"].as_str().unwrap();
    let event = |event: &str, person: u128, properties: Value| {
        let mut all = json!({"$survey_id": id});
        all.as_object_mut()
            .unwrap()
            .extend(properties.as_object().unwrap().clone());
        json!({"event": event, "person_id": Uuid::from_u128(person),
            "distinct_id": format!("d{person}"), "properties": all})
    };
    let archived = Uuid::now_v7();
    let mut spam = event("survey sent", 5, json!({"$survey_response_q1": 0}));
    spam["uuid"] = json!(archived);
    api.events(&[
        event("survey shown", 1, json!({})),
        event("survey shown", 2, json!({})),
        event("survey shown", 3, json!({})),
        event("survey shown", 4, json!({})),
        event("survey shown", 5, json!({})),
        // Two parts of one response.
        event(
            "survey sent",
            1,
            json!({"$survey_submission_id": "s1", "$survey_completed": false,
            "$survey_response_q1": 10}),
        ),
        event(
            "survey sent",
            1,
            json!({"$survey_submission_id": "s1", "$survey_completed": true,
            "$survey_response_q1": 10, "$survey_response_q2": ["Rojo", "Blue", "Pink"],
            "$survey_response_q3": "=1+1, \"nice\"", "$browser": "Chrome"}),
        ),
        // An old SDK sends the place of the question.
        event(
            "survey sent",
            2,
            json!({"$survey_response": "6", "$survey_response_1": ["Red"]}),
        ),
        // Closed after the first answer.
        event(
            "survey dismissed",
            3,
            json!({"$survey_partially_completed": true,
            "$survey_submission_id": "s3", "$survey_response_q1": 8}),
        ),
        event(
            "survey dismissed",
            4,
            json!({"$survey_partially_completed": false}),
        ),
        spam,
        // Of another survey.
        json!({"event": "survey sent", "properties": {"$survey_id": Uuid::now_v7()}}),
    ])
    .await;
    let archive = format!("{path}/responses/{archived}/archive");
    assert_eq!(api.ok("POST", &archive, json!({})).await, 200);

    let all = api.ok("GET", &format!("{path}/stats"), json!(null)).await;
    assert_eq!(all["stats"]["survey sent"]["total_count"], 4);
    let query = "exclude_archived=true&include_per_question_stats=true&include_days=true";
    let stats = api
        .ok("GET", &format!("{path}/stats?{query}"), json!(null))
        .await;
    assert_eq!(stats["stats"]["survey shown"]["total_count"], 5);
    assert_eq!(stats["stats"]["survey sent"]["total_count"], 3);
    assert_eq!(stats["stats"]["survey sent"]["unique_persons"], 3);
    assert_eq!(stats["stats"]["survey dismissed"]["total_count"], 1);
    assert_eq!(stats["rates"]["response_rate"], 60.0);
    assert_eq!(stats["days"][0]["sent"], 3);
    let [nps, colours, why] = &stats["per_question_stats"].as_array().unwrap()[..] else {
        panic!("{stats}")
    };
    assert_eq!(nps["distribution"], json!({"10": 1, "6": 1, "8": 1}));
    assert_eq!(
        nps["nps"],
        json!({"promoters": 1, "passives": 1, "detractors": 1, "score": 0.0})
    );
    assert_eq!(nps["average"], 8.0);
    assert_eq!(colours["response_count"], 2);
    assert_eq!(
        colours["distribution"],
        json!({"Red": 2, "Blue": 1, "<other>": 1})
    );
    assert_eq!(
        (&why["response_count"], &why["distribution"]),
        (&json!(1), &json!({}))
    );

    filtered_results(&api, &path).await;

    let list = api
        .ok("GET", &format!("{path}/responses?limit=2"), json!(null))
        .await;
    assert_eq!(
        (list["results"].as_array().unwrap().len(), &list["has_more"]),
        (2, &json!(true))
    );
    let low = format!("{path}/responses?question_id=q1&score_lte=6&exclude_archived=true");
    let low = api.ok("GET", &low, json!(null)).await;
    assert_eq!(low["results"].as_array().unwrap().len(), 1, "{low}");
    assert_eq!(low["results"][0]["distinct_id"], "d2");
    assert_eq!(low["results"][0]["answers"][0]["answer"], "6");
    let high = api
        .ok(
            "GET",
            &format!("{path}/responses?question_id=q3"),
            json!(null),
        )
        .await;
    assert_eq!(high["results"][0]["completed"], true);
    assert_eq!(high["results"][0]["extra"]["browser"], "Chrome");

    let auth = format!("Test {}", api.team.id);
    let export = api.path(&format!("{path}/responses/export?exclude_archived=true"));
    let (status, csv) = api.raw(Some(&auth), "GET", &export, "").await;
    assert_eq!((status, csv.lines().count()), (200, 4), "{csv}");
    assert!(
        csv.starts_with("submitted_at,distinct_id,person_id,completed,How likely?,Which?,Why?,")
    );
    assert!(
        csv.contains(",10,Rojo; Blue; Pink,\"'=1+1, \"\"nice\"\"\","),
        "{csv}"
    );

    let counts = api
        .ok("GET", "/responses_count?exclude_archived=true", json!(null))
        .await;
    assert_eq!(counts[id], 3);
    let global = api.ok("GET", "/stats?date_from=-7d", json!(null)).await;
    assert_eq!(global["stats"]["survey sent"]["total_count"], 4);
    let restore = format!("{path}/responses/{archived}/unarchive");
    api.ok("POST", &restore, json!({})).await;
    let left = api
        .ok(
            "GET",
            &format!("{path}/archived-response-uuids"),
            json!(null),
        )
        .await;
    assert_eq!(left, json!([]));
}

/// For an address.
fn encoded(value: &Value) -> String {
    let bytes = value.to_string().into_bytes();
    bytes.iter().map(|byte| format!("%{byte:02X}")).collect()
}

/// Of the events in `results`: 10 with colours and a text, 6 with a colour, 8, and an archived 0.
async fn filtered_results(api: &Api, path: &str) {
    let count = async |name: &str, filter: Value| {
        let filter = format!("{name}={}&exclude_archived=true", encoded(&filter));
        let list = format!("{path}/responses?{filter}");
        let list = api.ok("GET", &list, json!(null)).await;
        let stats = format!("{path}/stats?{filter}&include_per_question_stats=true");
        let stats = api.ok("GET", &stats, json!(null)).await;
        let sent = &stats["stats"]["survey sent"]["total_count"];
        let found = list["results"].as_array().unwrap().len();
        assert_eq!(sent, &json!(found), "{filter}");
        (found, stats)
    };
    let answer = |question: &str, operator: &str, value: Value| {
        json!([{"question_id": question, "operator": operator, "value": value}])
    };
    for (question, operator, value, expected) in [
        ("q1", "exact", json!(["10"]), 1),
        ("q1", "exact", json!(["10", "6"]), 2),
        ("q1", "is_not", json!("10"), 2),
        ("q1", "gt", json!(6), 2),
        ("q1", "lte", json!("6"), 1),
        ("q1", "is_set", json!(null), 3),
        // The name of the choice stands for its translations.
        ("q2", "exact", json!("Red"), 2),
        ("q2", "exact", json!("Blue"), 1),
        ("q2", "exact", json!("<other>"), 1),
        ("q2", "is_not_set", json!(null), 1),
        ("q3", "icontains", json!("NICE"), 1),
        ("q3", "not_icontains", json!("nice"), 2),
        ("q3", "regex", json!("^=1\\+1"), 1),
        ("q3", "exact", json!("it's \\ not there"), 0),
    ] {
        let filter = answer(question, operator, value.clone());
        let (found, stats) = count("answers", filter).await;
        assert_eq!(found, expected, "{question} {operator} {value}");
        // Who saw it stays the same.
        assert_eq!(stats["stats"]["survey shown"]["total_count"], 5);
    }
    let mut both = answer("q1", "gt", json!(6));
    let second = answer("q2", "exact", json!("Red"))[0].clone();
    both.as_array_mut().unwrap().push(second);
    assert_eq!(count("answers", both).await.0, 1);

    let browser = |value: &str| json!({"type": "event", "key": "$browser", "value": [value], "operator": "exact"});
    let (found, stats) = count("properties", json!([browser("Chrome")])).await;
    assert_eq!(found, 1);
    assert_eq!(stats["stats"]["survey shown"]["total_count"], 0);
    let any = json!({"type": "OR", "values": [browser("Chrome"), browser("Safari")]});
    assert_eq!(count("properties", any).await.0, 1);
    assert_eq!(count("properties", json!([browser("Safari")])).await.0, 0);
    assert_eq!(count("properties", json!([])).await.0, 3);

    for wrong in [
        json!("x"),
        answer("unknown", "exact", json!("a")),
        answer("q1", "gt", json!("a")),
        answer("q1", "exact", json!(null)),
        answer("q1", "between", json!("a")),
        answer("q3", "regex", json!("(")),
    ] {
        let path = format!("{path}/responses?answers={}", encoded(&wrong));
        api.refused("GET", &path, json!(null), "answers").await;
    }
    let path = format!("{path}/stats?properties=%7B");
    api.refused("GET", &path, json!(null), "properties").await;
}

#[tokio::test]
async fn limits_and_repeats() {
    let api = Api::start().await;
    let mut limited = survey("Limited");
    limited["responses_limit"] = 2.into();
    let (limited, created) = api.create(limited).await;
    api.ok("POST", &format!("{limited}/launch"), json!({}))
        .await;
    let sent = json!({"event": "survey sent", "properties": {"$survey_id": created["id"]}});
    api.events(std::slice::from_ref(&sent)).await;
    api.upkeep().await;
    assert_eq!(
        api.ok("GET", &limited, json!(null)).await["end_date"],
        Value::Null
    );
    api.events(&[sent]).await;
    api.upkeep().await;
    let survey_now = api.ok("GET", &limited, json!(null)).await;
    assert!(survey_now["end_date"].is_string());
    assert_eq!(survey_now["internal_targeting_flag"]["active"], false);
    // It goes on when somebody wants that.
    api.ok("PATCH", &limited, json!({"end_date": null})).await;
    api.upkeep().await;
    assert_eq!(
        api.ok("GET", &limited, json!(null)).await["end_date"],
        Value::Null
    );

    let mut repeated = survey("Repeated");
    let days_ago = |days| (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    for (name, value) in [
        ("schedule", json!("recurring")),
        ("iteration_count", json!(3)),
        ("iteration_frequency_days", json!(10)),
        ("start_date", json!(days_ago(1))),
    ] {
        repeated[name] = value;
    }
    let (repeated, first) = api.create(repeated).await;
    assert_eq!(first["current_iteration"], 1);
    let starts = first["iteration_start_dates"].as_array().unwrap();
    assert_eq!(starts.len(), 3);
    let id = Uuid::parse_str(first["id"].as_str().unwrap()).unwrap();
    let answered = json!({format!("$survey_responded/{id}/1"): true});
    let key = &first["internal_targeting_flag"]["key"];
    assert!(!api.sees(key, answered.clone()).await);
    let age = async |days: i64| {
        sqlx::query("UPDATE surveys SET start_date = now() - $2 * interval '1 day' WHERE id = $1")
            .bind(id)
            .bind(days as f64)
            .execute(&api.context.postgres)
            .await
            .unwrap();
        api.upkeep().await;
        api.ok("GET", &repeated, json!(null)).await
    };
    assert_eq!(age(12).await["current_iteration"], 2);
    assert!(api.sees(key, answered).await, "asked again");
    assert!(
        age(31).await["end_date"].is_string(),
        "after the last repeat"
    );
}

#[tokio::test]
async fn pages() {
    let api = Api::start().await;
    let mut draft = survey("Page </script><script>alert(1)</script>");
    draft["type"] = "external_survey".into();
    // How to compare is no condition.
    draft["conditions"] = json!({"urlMatchType": "icontains", "url": ""});
    let (path, created) = api.create(draft).await;
    let page = format!("/external_surveys/{}", created["id"].as_str().unwrap());
    let get = async |path: &str| {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let response = api.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let policy = response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, policy, String::from_utf8(body.to_vec()).unwrap())
    };
    // A draft, one that never was, no id, and a pop-up: nobody can tell them apart.
    let draft = get(&page).await;
    assert_eq!(draft.0, 404);
    let unknown = format!("/external_surveys/{}", Uuid::now_v7());
    let (popup, popup_id) = api.create(survey("Pop-up")).await;
    api.ok("POST", &format!("{popup}/launch"), json!({})).await;
    let popup_page = format!("/external_surveys/{}", popup_id["id"].as_str().unwrap());
    for other in [&unknown, "/external_surveys/nothing", &popup_page] {
        assert_eq!(get(other).await, draft, "{other}");
    }

    api.ok("POST", &format!("{path}/launch"), json!({})).await;
    let (status, policy, html) = get(&page).await;
    assert_eq!(status, 200, "{html}");
    assert!(policy.starts_with("sandbox ") && !policy.contains("allow-same-origin"));
    assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
    assert!(html.contains(&api.team.api_token));
    assert!(!html.contains("<script>alert"), "{html}");
    assert!(html.contains("<title>Page &lt;/script&gt;"), "{html}");
    // Nothing of it is for the team only.
    for private in [
        "created_by",
        "_flag_key",
        "responses_limit",
        "conditions",
        "schedule",
        "start_date\":\"",
    ] {
        assert!(!html.contains(private), "{private}: {html}");
    }

    let embed = json!({"enable_iframe_embedding": true});
    api.ok("PATCH", &path, embed).await;
    assert!(get(&page).await.1.contains("frame-ancestors *"));
    api.ok("POST", &format!("{path}/stop"), json!({})).await;
    assert_eq!(get(&page).await, draft);
}

#[tokio::test]
async fn spreads_responses() {
    let api = Api::start().await;
    let mut spread = survey("Spread");
    // Two on the first day.
    spread["response_sampling_limit"] = 8.into();
    let (path, created) = api.create(spread).await;
    assert_eq!(created["response_sampling_interval_type"], "week");
    let plan = created["response_sampling_daily_limits"].as_str().unwrap();
    let plan: Value = serde_json::from_str(plan).unwrap();
    assert_eq!(plan[0]["daily_response_limit"], 2, "{plan}");
    assert_eq!(plan[6]["daily_response_limit"], 8, "{plan}");
    api.ok("POST", &format!("{path}/launch"), json!({})).await;
    let is_shown = async || {
        let shown = api.for_sdk(&api.team).await;
        shown.iter().any(|survey| survey["id"] == created["id"])
    };
    let sent = json!({"event": "survey sent", "properties": {"$survey_id": created["id"]}});
    api.events(std::slice::from_ref(&sent)).await;
    api.upkeep().await;
    assert!(is_shown().await);
    api.events(&[sent]).await;
    api.upkeep().await;
    assert!(!is_shown().await, "enough for today");
    // It only waits.
    assert_eq!(
        api.ok("GET", &path, json!(null)).await["end_date"],
        Value::Null
    );

    // A day later there is room again.
    let id = Uuid::parse_str(created["id"].as_str().unwrap()).unwrap();
    sqlx::query(
        "UPDATE surveys SET paused_until = paused_until - interval '1 day', \
         response_sampling_start_date = response_sampling_start_date - interval '1 day' \
         WHERE id = $1",
    )
    .bind(id)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    app_flags::surveys::changed(api.team.id).await;
    api.upkeep().await;
    assert!(is_shown().await, "the next day");

    let off = json!({"response_sampling_limit": 0});
    let off = api.ok("PATCH", &path, off).await;
    assert_eq!(off["response_sampling_start_date"], Value::Null);
    assert_eq!(off["response_sampling_daily_limits"], Value::Null);
}

/// The days after them must be dates too, or nobody could read the list any more.
#[tokio::test]
async fn impossible_dates() {
    let api = Api::start().await;
    let (path, _) = api.create(survey("Far")).await;
    for name in ["start_date", "end_date", "response_sampling_start_date"] {
        for date in ["+262142-12-31T00:00:00Z", "1969-12-31T00:00:00Z"] {
            let change = json!({name: date, "response_sampling_limit": 5});
            let (status, answer) = api.call("PATCH", &path, change).await;
            assert_eq!((status, &answer["attr"]), (400, &json!(name)), "{answer}");
        }
    }
    let change = json!({"start_date": "2200-01-01T00:00:00Z", "response_sampling_limit": 5,
        "response_sampling_start_date": "2200-01-01T00:00:00Z", "schedule": "recurring",
        "iteration_count": 500, "iteration_frequency_days": 365});
    api.ok("PATCH", &path, change).await;
    api.ok("GET", "", json!(null)).await;
}

/// Anybody can send answers of nearly 1 MB.
#[tokio::test]
async fn long_answers() {
    let api = Api::start().await;
    let mut long = survey("Long");
    long["questions"] = (0..10)
        .map(|n| json!({"type": "open", "id": format!("q{n}"), "question": format!("Q{n}")}))
        .collect();
    let (path, created) = api.create(long).await;
    api.ok("POST", &format!("{path}/launch"), json!({})).await;
    let send = async |count: usize, properties: Value| {
        let mut event = json!({"event": "survey sent", "properties": properties});
        event["properties"]["$survey_id"] = created["id"].clone();
        api.events(&vec![event; count]).await;
    };
    let text = "ü\n\"".repeat(200_000);
    let properties = json!({"$survey_response_q0": text, "$survey_response_q1": ["a", text],
        "$survey_response_q2": "short", "$current_url": "u".repeat(300_000)});
    send(20, properties).await;

    let list = format!("{path}/responses?limit=500");
    let found = api.ok("GET", &list, json!(null)).await;
    let results = found["results"].as_array().unwrap();
    assert_eq!(results.len(), 20);
    let answers = &results[0]["answers"];
    let start = text.chars().take(20_000).collect::<String>() + " …";
    assert!(answers[0]["answer"] == *start);
    let choices = answers[1]["answer"].as_str().unwrap();
    assert!(choices.starts_with("[\"a\",") && choices.ends_with(" …"));
    assert_eq!(answers[2]["answer"], "short");
    let url = "u".repeat(20_000) + " …";
    assert!(results[0]["extra"]["current_url"] == *url);
    let stats = format!("{path}/stats?include_per_question_stats=true");
    api.ok("GET", &stats, json!(null)).await;

    // More than one answer of the database can have, so it takes some pages.
    let auth = format!("Test {}", api.team.id);
    let export = api.path(&format!("{path}/responses/export"));
    let (status, csv) = api.raw(Some(&auth), "GET", &export, "").await;
    assert_eq!(status, 200);
    let last: Vec<&str> = csv
        .split("\r\n")
        .filter_map(|row| row.rsplit(',').next())
        .collect();
    let ids: std::collections::HashSet<&str> = last
        .iter()
        .copied()
        .filter(|id| Uuid::parse_str(id).is_ok())
        .collect();
    assert_eq!((last.len(), ids.len()), (22, 20));
    assert_eq!(csv.matches(&text.replace('"', "\"\"")).count(), 40);

    // Even the first characters of all of them are too much for one page.
    let middle = "x".repeat(20_000);
    let all: serde_json::Map<String, Value> = (0..10)
        .map(|n| (format!("$survey_response_q{n}"), json!(middle)))
        .collect();
    send(200, all.into()).await;
    let (status, body) = api.raw(Some(&auth), "GET", &api.path(&list), "").await;
    assert_eq!(status, 400, "{}", &body[..body.len().min(300)]);
    assert!(body.contains("too long for one page"), "{body}");
    let few = format!("{path}/responses?limit=50");
    let few = api.ok("GET", &few, json!(null)).await;
    assert_eq!(few["results"].as_array().unwrap().len(), 50);
}
