//! AI events and the MCP server on the whole server, with real API keys.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use app_core::config::Config;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Person {
    http: Client,
    url: String,
    cookie: String,
    project: i64,
    token: String,
}

impl Person {
    async fn sign_up(url: &str) -> Self {
        // Or this person gets the id of the one that other tests expect.
        app_core::testing::seed(&app_core::testing::context()).await;
        let http = Client::new();
        let name = Uuid::new_v4().simple().to_string();
        let answer = http
            .post(format!("{url}/api/signup/"))
            .header("origin", url)
            .json(
                &json!({"email": format!("{name}@example.com"), "organization_name": "Test",
                "password": "correct horse battery staple 42"}),
            )
            .send()
            .await
            .unwrap();
        let cookies = answer.headers().get_all("set-cookie").iter();
        let cookies: Vec<_> = cookies
            .map(|cookie| {
                cookie
                    .to_str()
                    .unwrap()
                    .split(';')
                    .next()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        let mut person = Self {
            http,
            url: url.into(),
            cookie: cookies.join("; "),
            project: 0,
            token: String::new(),
        };
        let projects = person.get("/api/projects/").await.1;
        person.project = projects["results"][0]["id"].as_i64().unwrap();
        person.token = projects["results"][0]["api_token"].as_str().unwrap().into();
        person
    }

    async fn get(&self, path: &str) -> (u16, Value) {
        let request = self.http.get(format!("{}{path}", self.url));
        let answer = request.header("cookie", &self.cookie).send().await.unwrap();
        (
            answer.status().as_u16(),
            answer.json().await.unwrap_or_default(),
        )
    }

    async fn key(&self, scopes: &[&str]) -> String {
        let answer = self
            .http
            .post(format!("{}/api/personal_api_keys/", self.url))
            .header("cookie", &self.cookie)
            .header("origin", &self.url)
            .json(&json!({"label": "MCP", "scopes": scopes}))
            .send()
            .await
            .unwrap();
        let key: Value = answer.json().await.unwrap();
        key["value"]
            .as_str()
            .unwrap_or_else(|| panic!("{key}"))
            .to_owned()
    }

    async fn mcp(&self, key: &str, method: &str, params: Value) -> (u16, Value) {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let request = self.http.post(format!("{}/mcp", self.url)).json(&message);
        // The cookie must not count.
        let request = request.header("cookie", &self.cookie).bearer_auth(key);
        let answer = request.send().await.unwrap();
        (
            answer.status().as_u16(),
            answer.json().await.unwrap_or_default(),
        )
    }

    /// The text of the answer, and whether it is an error.
    async fn tool(&self, key: &str, name: &str, arguments: Value) -> (String, bool) {
        let params = json!({"name": name, "arguments": arguments});
        let (status, body) = self.mcp(key, "tools/call", params).await;
        assert_eq!(status, 200, "{body}");
        let text = body["result"]["content"][0]["text"].as_str();
        let text = text.unwrap_or_else(|| panic!("{body}")).to_owned();
        (text, body["result"]["isError"] == true)
    }
}

async fn until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = check().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{what} did not happen")
}

#[tokio::test(flavor = "multi_thread")]
async fn from_the_sdk_to_the_assistant() {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.clone()),
        "DATA_DIR" => Some(data.path().to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" => Some("true".into()),
        _ => std::env::var(name).ok(),
    })
    .unwrap();
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    let http = Client::new();
    until("ready", async || {
        let answer = http.get(format!("{url}/_ready")).send().await.ok()?;
        answer.status().is_success().then_some(())
    })
    .await;
    let ann = Person::sign_up(&url).await;
    let eve = Person::sign_up(&url).await;

    // An SDK sends a generation in a batch, and a span comes from OpenTelemetry.
    let trace = "0af7651916cd43dd8448eb211c80319c";
    let sent = json!({"api_key": ann.token, "batch": [{"event": "$ai_generation",
        "distinct_id": "someone", "uuid": Uuid::now_v7(), "properties": {
            "$ai_trace_id": trace, "$ai_model": "gpt-4o-mini", "$ai_provider": "openai",
            "$ai_input_tokens": 1000, "$ai_output_tokens": 500, "$ai_latency": 1,
            "$ai_input": [{"role": "user", "content": "What is up?"}]}}]});
    let answer = http
        .post(format!("{url}/batch/"))
        .json(&sent)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    let now = u64::try_from(chrono::Utc::now().timestamp_nanos_opt().unwrap()).unwrap();
    let span = json!({"resourceSpans": [{"scopeSpans": [{"spans": [{
        "traceId": trace, "spanId": "00f067aa0ba902b7", "name": "agent",
        "startTimeUnixNano": (now - 2_000_000_000).to_string(), "endTimeUnixNano": now.to_string(),
        "attributes": [{"key": "gen_ai.agent.name", "value": {"stringValue": "Helper"}}]}]}]}]});
    let otel = http
        .post(format!("{url}/i/v0/ai/otel/v1/traces"))
        .bearer_auth(&ann.token);
    assert_eq!(otel.json(&span).send().await.unwrap().status(), 200);

    let path = format!("/api/projects/{}/ai/traces/", ann.project);
    let row = until("the trace", async || {
        let (status, page) = ann.get(&path).await;
        assert_eq!(status, 200, "{page}");
        (page["results"][0]["events"] == 2).then(|| page["results"][0].clone())
    })
    .await;
    assert_eq!(
        (&row["cost"], &row["name"]),
        (&json!(0.00045), &json!("Helper"))
    );

    // The assistant.
    let all = ann.key(&["*"]).await;
    let (status, hello) = ann
        .mcp(&all, "initialize", json!({"protocolVersion": "2025-06-18"}))
        .await;
    assert_eq!(
        (status, &hello["result"]["protocolVersion"]),
        (200, &json!("2025-06-18"))
    );
    let (traces, failed) = ann.tool(&all, "query-llm-traces-list", json!({})).await;
    assert!(!failed && traces.contains(trace), "{traces}");
    let sql = json!({"query": "SELECT count() FROM events WHERE event = '$ai_generation'"});
    let (rows, failed) = ann.tool(&all, "execute-sql", sql.clone()).await;
    assert!(!failed && rows.contains(r#""results":[[1]]"#), "{rows}");
    let (persons, failed) = ann
        .tool(&all, "persons-list", json!({"search": "someone"}))
        .await;
    assert!(!failed && persons.contains("someone"), "{persons}");
    let flag = json!({"key": "from-mcp", "name": "Made by an assistant", "active": false,
        "filters": {"groups": [{"properties": [], "rollout_percentage": 0}]}});
    let (flag, failed) = ann.tool(&all, "create-feature-flag", flag).await;
    assert!(!failed && flag.contains("from-mcp"), "{flag}");
    let prompt = json!({"name": "greeting", "prompt": "Hello"});
    assert!(!ann.tool(&all, "llma-prompt-create", prompt).await.1);
    let (error, failed) = ann
        .tool(&all, "execute-sql", json!({"query": "SELEC 1"}))
        .await;
    assert!(failed && error.starts_with("400"), "{error}");

    // Only what the key may do.
    let flags = ann.key(&["feature_flag:read"]).await;
    let (_, list) = ann.mcp(&flags, "tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2, "{tools:?}");
    let own = json!({"project_id": ann.project});
    let (text, failed) = ann.tool(&flags, "feature-flag-get-all", own.clone()).await;
    assert!(!failed && text.contains("from-mcp"), "{text}");
    for name in [
        "create-feature-flag",
        "persons-list",
        "query-llm-traces-list",
    ] {
        assert!(ann.tool(&flags, name, own.clone()).await.1, "{name}");
    }

    // Other people's projects, and no key.
    let foreign = eve.key(&["*"]).await;
    for name in [
        "query-llm-traces-list",
        "feature-flag-get-all",
        "persons-list",
        "llma-prompt-list",
    ] {
        let (text, failed) = eve.tool(&foreign, name, own.clone()).await;
        assert!(failed && text.starts_with("404"), "{name}: {text}");
    }
    let mut foreign_sql = sql;
    foreign_sql["project_id"] = json!(ann.project);
    assert!(eve.tool(&foreign, "execute-sql", foreign_sql).await.1);
    assert_eq!(ann.mcp("phx_wrong", "tools/list", json!({})).await.0, 401);
    let nobody = http
        .post(format!("{url}/mcp"))
        .header("cookie", &ann.cookie);
    let nobody = nobody.json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    assert_eq!(
        nobody.send().await.unwrap().status(),
        401,
        "a session is not enough"
    );

    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(30), server).await;
    ended.unwrap().unwrap().unwrap();
}
