//! The recorded requests of SDKs, answered from the lane's database.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use app_core::auth::{Authorizer, Level, ProjectAccess, Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use app_core::teams::Team;
use app_core::testing;
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const NO_DEFINITIONS: &str = "phs_fixture_no_definitions";
/// Takes longer to check than SDKs wait.
const SLOW: &str = "phs_fixture_slow_key";

/// Knows the keys of the fixtures.
struct FixtureAuth {
    project: Arc<Team>,
    other: Arc<Team>,
}

#[async_trait]
impl Authorizer for FixtureAuth {
    async fn team(&self, _: &HeaderMap, _: TeamId, _: Scope) -> Result<TeamAccess, ApiError> {
        Err(ApiError::NotAuthenticated)
    }

    async fn project(
        &self,
        _: &HeaderMap,
        _: ProjectId,
        _: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        Err(ApiError::NotAuthenticated)
    }

    async fn instance_admin(&self, _: &HeaderMap, _: bool) -> Result<UserId, ApiError> {
        Err(ApiError::NotAuthenticated)
    }

    async fn sdk(
        &self,
        headers: &HeaderMap,
        token: Option<&str>,
        _: Scope,
    ) -> Result<TeamAccess, ApiError> {
        let key = headers
            .get(header::AUTHORIZATION)
            .and_then(|key| key.to_str().ok());
        let key = key
            .and_then(|key| key.strip_prefix("Bearer "))
            .unwrap_or_default();
        if key == SLOW {
            tokio::time::sleep(std::time::Duration::from_secs(8)).await;
        }
        let (team, user_id) = match (key, token) {
            ("phs_fixture_secret_key" | SLOW, None) => (&self.project, None),
            (NO_DEFINITIONS, None) => (&self.other, None),
            ("phx_fixture_personal_key", Some(token)) if token == self.project.api_token => {
                (&self.project, Some(UserId(1)))
            }
            _ => return Err(ApiError::NotAuthenticated),
        };
        Ok(TeamAccess {
            team: Arc::clone(team),
            user_id,
            level: Level::Member,
        })
    }
}

/// The project of `project.json`. Its ids are unique in the database, and
/// [`Server::with_fixture_ids`] turns them back.
struct Server {
    context: Context,
    router: Router,
    team: i64,
}

impl Server {
    async fn start() -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        let other = testing::new_team(&context).await;
        let project = common::read("project.json");
        store_project(&context, &team, &project).await;
        let id = team.id.0;
        let team = Team {
            api_token: project["token"].as_str().unwrap().into(),
            replay_enabled: false,
            ..team
        };
        let auth = FixtureAuth {
            project: Arc::new(team.clone()),
            other: Arc::new(other.clone()),
        };
        let context = Context {
            auth: Arc::new(auth),
            ..testing::context_with(vec![team, other])
        };
        let router = app_flags::routes().split_for_parts().0;
        Self {
            router: router.with_state(context.clone()),
            context,
            team: id,
        }
    }

    async fn send(&self, request: &Value) -> (u16, HeaderMap, Vec<u8>) {
        let mut path = request["path"].as_str().unwrap().to_owned();
        path = path.replace(
            "/feature_flags/1/",
            &format!("/feature_flags/{}/", self.team * 1000 + 1),
        );
        let query = request["query"].as_array().cloned().unwrap_or_default();
        let mut uri: reqwest::Url = format!("http://localhost{path}").parse().unwrap();
        if !query.is_empty() {
            let pairs = query
                .iter()
                .map(|pair| (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()));
            uri.query_pairs_mut().extend_pairs(pairs);
        }
        let uri = uri
            .as_str()
            .trim_start_matches("http://localhost")
            .to_owned();
        let mut builder = Request::builder()
            .method(request["method"].as_str().unwrap())
            .uri(uri);
        for (name, value) in request["headers"].as_object().unwrap() {
            builder = builder.header(name, value.as_str().unwrap());
        }
        let text = request["body"].as_str().unwrap_or_default();
        let body = match request["body_encoding"].as_str() {
            Some("base64") => base64::engine::general_purpose::STANDARD
                .decode(text)
                .unwrap(),
            _ => text.as_bytes().to_vec(),
        };
        let request = builder.body(Body::from(body)).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let body = body.collect().await.unwrap().to_bytes().to_vec();
        (parts.status.as_u16(), parts.headers, body)
    }

    fn with_fixture_ids(&self, value: &mut Value) {
        match value {
            Value::Number(number) => match number.as_i64() {
                Some(id) if id == self.team => *value = 1.into(),
                Some(id) if id / 1000 == self.team => *value = (id % 1000).into(),
                _ => {}
            },
            Value::Array(items) => items
                .iter_mut()
                .for_each(|item| self.with_fixture_ids(item)),
            Value::Object(items) => {
                items
                    .values_mut()
                    .for_each(|item| self.with_fixture_ids(item));
            }
            _ => {}
        }
    }

    /// A body as in the fixtures: JSON with their ids, or text.
    fn body(&self, body: &[u8]) -> Value {
        let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
            return String::from_utf8_lossy(body).into_owned().into();
        };
        self.with_fixture_ids(&mut value);
        if let Value::Object(answer) = &mut value {
            if let Some(id) = answer.get_mut("requestId") {
                assert!(id.as_str().unwrap().parse::<uuid::Uuid>().is_ok());
                *id = uuid::Uuid::nil().to_string().into();
            }
            if let Some(time) = answer.get_mut("evaluatedAt") {
                assert!(time.as_i64().unwrap() > 1_700_000_000_000);
                *time = 0.into();
            }
        }
        value
    }

    /// Compares everything the fixture expects.
    async fn compare(&self, case: &Value) -> Result<(), String> {
        let (status, headers, body) = self.send(&case["request"]).await;
        let expected = &case["expected"];
        common::same(u64::from(status), expected["status"].as_u64().unwrap())?;
        for (name, value) in expected["headers"].as_object().unwrap() {
            let found = headers
                .get_all(name)
                .iter()
                .map(|value| value.to_str().unwrap());
            let found = found.collect::<Vec<_>>().join(", ");
            if found != value.as_str().unwrap() {
                return Err(format!("header {name} is {found:?}, expected {value}"));
            }
        }
        let expected = expected["body"].as_str().unwrap_or_default();
        let expected = serde_json::from_str(expected).unwrap_or_else(|_| expected.into());
        common::same(self.body(&body), expected)
    }
}

async fn store_project(context: &Context, team: &Team, project: &Value) {
    let id = |id: &Value| team.id.0 * 1000 + id.as_i64().unwrap();
    let postgres = &context.postgres;
    for (name, index) in project["group_type_mapping"].as_object().unwrap() {
        sqlx::query(
            "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, $2, $3)",
        )
        .bind(team.project_id)
        .bind(index.as_i64().unwrap() as i16)
        .bind(name)
        .execute(postgres)
        .await
        .unwrap();
    }
    let person = &project["stored_person"];
    let (person_id, uuid): (i64, uuid::Uuid) = sqlx::query_as(
        "INSERT INTO persons (team_id, uuid, properties, created_at) \
         VALUES ($1, gen_random_uuid(), $2, now()) RETURNING id, uuid",
    )
    .bind(team.id)
    .bind(&person["properties"])
    .fetch_one(postgres)
    .await
    .unwrap();
    for distinct_id in person["distinct_ids"].as_array().unwrap() {
        sqlx::query(
            "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) VALUES ($1, $2, $3)",
        )
        .bind(team.id)
        .bind(distinct_id.as_str().unwrap())
        .bind(person_id)
        .execute(postgres)
        .await
        .unwrap();
    }
    for cohort in project["cohorts"].as_array().unwrap() {
        let is_static = cohort["is_static"] == true;
        sqlx::query(
            "INSERT INTO cohorts (id, project_id, name, is_static, filters) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id(&cohort["id"]))
        .bind(team.project_id)
        .bind(cohort["name"].as_str().unwrap())
        .bind(is_static)
        .bind(&cohort["filters"])
        .execute(postgres)
        .await
        .unwrap();
        if project["cohort_memberships"][cohort["id"].to_string()] == true {
            sqlx::query(
                "INSERT INTO static_cohort_members (cohort_id, team_id, person_uuid) VALUES ($1, $2, $3)",
            )
            .bind(id(&cohort["id"]))
            .bind(team.id)
            .bind(uuid)
            .execute(postgres)
            .await
            .unwrap();
        }
    }
    for flag in project["flags"].as_array().unwrap() {
        let mut filters = flag["filters"].clone();
        for condition in filters["groups"].as_array_mut().unwrap() {
            for property in condition["properties"].as_array_mut().unwrap() {
                if property["type"] == "cohort" {
                    property["value"] = id(&property["value"]).into();
                }
            }
        }
        sqlx::query(
            "INSERT INTO feature_flags (id, team_id, key, name, active, version, filters, \
             is_remote_configuration) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id(&flag["id"]))
        .bind(team.id)
        .bind(flag["key"].as_str().unwrap())
        .bind(flag["name"].as_str().unwrap())
        .bind(flag["active"] == true)
        .bind(flag["version"].as_i64().unwrap() as i32)
        .bind(filters)
        .bind(flag["is_remote_configuration"] == true)
        .execute(postgres)
        .await
        .unwrap();
    }
}

fn report(directory: &str, count: usize, failures: &[String]) {
    println!("{directory}: {} of {count} passed", count - failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn flags() {
    let server = Server::start().await;
    let cases = common::cases("http/flags");
    assert!(cases.len() >= 73);
    let mut failures = Vec::new();
    for (name, case) in &cases {
        // There are no quotas here, so nothing says that one is used up.
        if name == "quota" {
            continue;
        }
        if let Err(error) = server.compare(case).await {
            failures.push(format!("{name}: {error}"));
        }
    }
    report("http/flags", cases.len() - 1, &failures);
}

/// The flags that are on, in any of the formats.
fn enabled(answer: &Value) -> BTreeMap<String, Value> {
    let mut found = BTreeMap::new();
    match &answer["featureFlags"] {
        Value::Array(keys) => {
            for key in keys {
                found.insert(key.as_str().unwrap().to_owned(), json!(true));
            }
        }
        Value::Object(flags) => found.extend(flags.clone()),
        _ => {}
    }
    for (key, flag) in answer["flags"].as_object().into_iter().flatten() {
        let variant = match &flag["variant"] {
            _ if flag.get("value").is_some() => "value",
            Value::Null => "enabled",
            _ => "variant",
        };
        found.insert(key.clone(), flag[variant].clone());
    }
    found.retain(|_, value| *value != false);
    found
}

/// PostHog's flags server answers `/decide` in the formats of `/flags`, unless a
/// proxy says that the request came for `/decide`. In front of PostHog is such a
/// proxy, so what SDKs know is its format. Here every request to `/decide` gets it.
#[tokio::test]
async fn decide() {
    let server = Server::start().await;
    let cases = common::cases("http/decide");
    assert!(cases.len() >= 16);
    let mut failures = Vec::new();
    let mut other_format = 0;
    for (name, case) in &cases {
        let proxied = case["request"]["headers"]
            .get("x-original-endpoint")
            .is_some();
        if proxied || case["request"]["method"] == "OPTIONS" {
            if let Err(error) = server.compare(case).await {
                failures.push(format!("{name}: {error}"));
            }
            continue;
        }
        other_format += 1;
        let (status, _, body) = server.send(&case["request"]).await;
        let expected = case["expected"]["body"].as_str().unwrap();
        let mut expected = enabled(&serde_json::from_str(expected).unwrap());
        let found = enabled(&server.body(&body));
        // The first version only lists keys.
        if found.values().all(|value| *value == true) {
            expected.values_mut().for_each(|value| *value = json!(true));
        }
        let result = common::same((status, found), (200, expected));
        if let Err(error) = result {
            failures.push(format!("{name}: {error}"));
        }
    }
    println!("{other_format} compared by their flags only");
    report("http/decide", cases.len(), &failures);
}

#[tokio::test]
async fn definitions() {
    let server = Server::start().await;
    let read = json!({
        "method": "GET", "path": "/flags/definitions", "query": [],
        "headers": {"authorization": "Bearer phs_fixture_secret_key"},
    });
    let (_, headers, _) = server.send(&read).await;
    let etag = headers["etag"].to_str().unwrap().to_owned();

    let cases = common::cases("http/flags-definitions");
    assert!(cases.len() >= 22);
    let mut failures = Vec::new();
    for (name, case) in &cases {
        // The definitions are read when they are needed, so they are always ready.
        if name == "not-ready" {
            let (status, _, body) = server.send(&case["request"]).await;
            assert_eq!((status, &server.body(&body)["flags"]), (200, &json!([])));
            continue;
        }
        // The ETag of the fixtures is made up.
        let text = case
            .to_string()
            .replace("W/\\\"fixture-1\\\"", &etag.replace('"', "\\\""));
        let mut case: Value = serde_json::from_str(&text).unwrap();
        let expected = case["expected"]["body"].as_str().unwrap_or_default();
        let (_, _, body) = server.send(&case["request"]).await;
        // The definitions in the fixture leave out some flags of the project.
        if let Ok(mut expected) = serde_json::from_str::<Value>(expected)
            && let Some(Value::Array(flags)) = server.body(&body).get("flags")
        {
            assert_eq!(flags.len(), 5, "{name}: all flags, also the disabled one");
            expected["flags"].as_array_mut().unwrap().extend(
                flags
                    .iter()
                    .filter(|flag| flag["id"].as_i64() > Some(2))
                    .cloned(),
            );
            let by_key = |flag: &Value| flag["key"].as_str().unwrap().to_owned();
            expected["flags"]
                .as_array_mut()
                .unwrap()
                .sort_by_key(by_key);
            case["expected"]["body"] = expected.to_string().into();
        }
        if let Err(error) = server.compare(&case).await {
            failures.push(format!("{name}: {error}"));
        }
    }
    report("http/flags-definitions", cases.len() - 1, &failures);
}

#[tokio::test]
async fn remote_config() {
    let server = Server::start().await;
    let cases = common::cases("http/remote-config");
    assert!(cases.len() >= 18);
    let mut failures = Vec::new();
    for (name, case) in &cases {
        if let Err(error) = server.compare(case).await {
            failures.push(format!("{name}: {error}"));
        }
    }
    report("http/remote-config", cases.len(), &failures);
}

/// These fixtures are requests only. The answers are described in the docs.
#[tokio::test]
async fn requests_at_the_start() {
    let server = Server::start().await;
    let config = common::read("project.json")["config"].clone();
    for directory in ["array-config", "surveys", "early-access-features"] {
        for (name, case) in common::cases(&format!("http/{directory}")) {
            let (status, headers, body) = server.send(&case["request"]).await;
            let origin = &case["request"]["headers"]["origin"];
            assert!(status == 200 || status == 204, "{name}: {status}");
            if let Some(origin) = origin.as_str() {
                assert_eq!(headers["access-control-allow-origin"], origin, "{name}");
            }
            let path = case["request"]["path"].as_str().unwrap();
            if path.ends_with("/config") {
                assert_eq!(server.body(&body), config, "{name}");
            } else if path.ends_with(".js") {
                let body = String::from_utf8(body).unwrap();
                assert!(body.contains("_POSTHOG_REMOTE_CONFIG['phc_fixture_project_token']"));
            } else if directory == "surveys" {
                assert_eq!(server.body(&body), json!({"surveys": []}), "{name}");
            } else {
                assert_eq!(
                    server.body(&body),
                    json!({"earlyAccessFeatures": []}),
                    "{name}"
                );
            }
        }
    }
}

/// Without a key nobody learns which projects exist, and with one only its own.
#[tokio::test]
async fn remote_config_checks_the_key_first() {
    let server = Server::start().await;
    let ask = async |project: String, key: Option<&str>| {
        let path = format!("/api/projects/{project}/feature_flags/beta/remote_config");
        let headers = match key {
            Some(key) => json!({"authorization": format!("Bearer {key}")}),
            None => json!({}),
        };
        let request = json!({"method": "GET", "path": path, "headers": headers});
        let (status, _, body) = server.send(&request).await;
        (status, server.body(&body))
    };
    let own = server.team.to_string();
    for key in [None, Some("phs_wrong"), Some("phx_wrong")] {
        let known = ask(own.clone(), key).await;
        assert_eq!(known.0, 401, "{key:?}");
        assert_eq!(ask("999999999".into(), key).await, known, "{key:?}");
    }
    let secret = Some("phs_fixture_secret_key");
    assert_eq!(ask(own, secret).await.0, 200);
    assert_eq!(ask("999999999".into(), secret).await.0, 404);
}

/// A secret key can be in many hands, so it does not open encrypted payloads.
#[tokio::test]
async fn a_secret_key_sees_no_encrypted_payload() {
    let server = Server::start().await;
    let sealed = server
        .context
        .secrets
        .seal_text("flag_payload", "\"hidden\"");
    sqlx::query(
        "INSERT INTO feature_flags (team_id, key, filters, is_remote_configuration, \
         has_encrypted_payloads) VALUES ($1, 'sealed', $2, true, true)",
    )
    .bind(server.team)
    .bind(json!({"groups": [{}], "payloads": {"true": sealed}}))
    .execute(&server.context.postgres)
    .await
    .unwrap();
    let ask = async |key: &str| {
        let request = json!({
            "method": "GET", "path": "/api/projects/@current/feature_flags/sealed/remote_config",
            "query": [["token", "phc_fixture_project_token"]],
            "headers": {"authorization": format!("Bearer {key}")},
        });
        let (status, _, body) = server.send(&request).await;
        assert_eq!(status, 200);
        server.body(&body)
    };
    let hidden = "\"********* (encrypted)\"";
    assert_eq!(ask("phs_fixture_secret_key").await, hidden);
    assert_eq!(ask("phx_fixture_personal_key").await, "\"hidden\"");
}

/// A small body must not fill the memory.
#[tokio::test]
async fn decompression_is_limited() {
    use std::io::Write;
    let server = Server::start().await;
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(&vec![b' '; 50 << 20]).unwrap();
    let packed = packed.finish().unwrap();
    let body = base64::engine::general_purpose::STANDARD.encode(packed);
    let request = json!({
        "method": "POST", "path": "/flags/", "query": [["v", "2"]],
        "headers": {"content-type": "application/json"}, "body": body, "body_encoding": "base64",
    });
    let (status, _, body) = server.send(&request).await;
    assert_eq!(status, 413);
    let text = String::from_utf8(body).unwrap();
    // It stops one byte above the limit.
    assert!(
        text.contains("exceeded 4194304 bytes (got 4194305)"),
        "{text}"
    );
}

#[tokio::test]
async fn a_slow_check_of_the_key_ends_in_time() {
    let server = Server::start().await;
    let paths = [
        "/flags/definitions",
        "/api/projects/@current/feature_flags/1/remote_config",
    ];
    let ask = async |path: &str| {
        let request = json!({"method": "GET", "path": path, "query": [],
                             "headers": {"authorization": format!("Bearer {SLOW}")}});
        let start = std::time::Instant::now();
        assert_eq!(server.send(&request).await.0, 503, "{path}");
        assert!(start.elapsed().as_millis() < 2500, "{:?}", start.elapsed());
    };
    futures::future::join_all(paths.map(ask)).await;
}
