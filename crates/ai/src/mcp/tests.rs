//! The server with an API that only repeats what it was asked.
#![allow(clippy::unwrap_used)]

use std::convert::Infallible;

use axum::http::{Method, Uri};
use axum::routing::any;
use http_body_util::BodyExt as _;
use tower::ServiceExt as _;

use super::*;

/// An API that answers with what it was asked. The key `Bearer one` has one project.
fn api() -> Router {
    let echo = async |method: Method, uri: Uri, headers: header::HeaderMap, body: String| {
        let key = headers[header::AUTHORIZATION].to_str().unwrap().to_owned();
        assert!(!headers.contains_key(header::COOKIE));
        if key == "Bearer wrong" {
            return (StatusCode::UNAUTHORIZED, Json(json!({"detail": "No."})));
        }
        let count = if key == "Bearer one" { 1 } else { 2 };
        if uri == "/api/personal_api_keys/@current/" {
            let scopes = match key.as_str() {
                "Bearer flags" => json!(["feature_flag:write"]),
                "Bearer app" => json!(["insight:read", "query:read"]),
                _ => json!(["*"]),
            };
            let id = if key == "Bearer app" { "oauth:5" } else { "5" };
            let mut about = json!({"id": id, "scopes": scopes, "scoped_teams": null});
            if key == "Bearer app" {
                about["default_team"] = 7.into();
            }
            return (StatusCode::OK, Json(about));
        }
        if uri == "/api/projects/" {
            let list: Vec<_> = (1..=count)
                .map(|id| json!({"id": id, "name": "Shop"}))
                .collect();
            return (StatusCode::OK, Json(json!({"results": list})));
        }
        if body.contains("SLOW") {
            tokio::time::sleep(QUICK + PULSE + Duration::from_millis(500)).await;
        }
        let asked = format!("{method} {uri} {body}");
        (StatusCode::OK, Json(json!({"asked": asked.trim()})))
    };
    let setup = Setup {
        doc: json!({}),
        secrets: confirm::tests::secrets(),
        answered: confirm::tests::answered(),
        site: "https://analytics.example".into(),
    };
    router(Router::new().fallback(any(echo)), setup)
}

/// A message as clients send it since 2026-07-28.
async fn modern(
    address: &str,
    key: &str,
    method: &str,
    mut parameters: Value,
    capabilities: Value,
) -> Response {
    parameters["_meta"]["io.modelcontextprotocol/protocolVersion"] = MODERN.into();
    parameters["_meta"]["io.modelcontextprotocol/clientCapabilities"] = capabilities;
    let name = ["name", "uri"].map(|name| parameters[name].as_str().map(str::to_owned));
    let message = json!({"jsonrpc": "2.0", "id": 9, "method": method, "params": parameters});
    let mut request = Request::post(address)
        .header("authorization", format!("Bearer {key}"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", MODERN)
        .header("mcp-method", method);
    if let Some(name) = name.into_iter().flatten().next() {
        request = request.header("mcp-name", name);
    }
    let request = request.body(Body::from(message.to_string())).unwrap();
    api().oneshot(request).await.unwrap()
}

async fn body(response: Response) -> Value {
    let body = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap_or_default()
}

/// The text of a tool that is called through `exec`.
async fn exec(address: &str, key: &str, command: &str) -> (String, bool) {
    let parameters = json!({"name": "exec", "arguments": {"command": command}});
    let answer = modern(address, key, "tools/call", parameters, json!({})).await;
    let answer = body(answer).await;
    let text = answer["result"]["content"][0]["text"].as_str();
    let text = text.unwrap_or_else(|| panic!("{answer}")).to_owned();
    (text, answer["result"]["isError"] == true)
}

async fn send(key: Option<&str>, message: Value) -> (StatusCode, Value) {
    let mut request = Request::post("/mcp").header("cookie", "session=1");
    if let Some(key) = key {
        request = request.header("authorization", format!("Bearer {key}"));
    }
    let request = request.body(Body::from(message.to_string())).unwrap();
    let response = api().oneshot(request).await.unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[test]
fn answers_with_too_many_values_are_not_read() {
    let trace = |values: usize| {
        let input = vec!["0"; values].join(",");
        format!(r#"{{"results":[{{"events":[{{"properties":{{"$ai_input":[{input}]}}}}]}}]}}"#)
    };
    let few = call::without_content(&trace(1000)).unwrap();
    assert!(few.contains("left_out") && few.len() < 200, "{few}");
    assert!(call::without_content(&trace(call::MAX_ANSWER_VALUES)).is_err());
}

async fn call_tool(name: &str, arguments: Value) -> (String, bool) {
    let parameters = json!({"name": name, "arguments": arguments});
    let message = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": parameters});
    let (status, body) = send(Some("one"), message).await;
    assert_eq!((status, &body["id"]), (StatusCode::OK, &json!(5)));
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    (text.to_owned(), body["result"]["isError"] == true)
}

#[tokio::test]
async fn greets_only_with_a_key() {
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-03-26"}});
    let (status, body) = send(Some("one"), hello.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(body["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(send(None, hello.clone()).await.0, 401);
    assert_eq!(send(Some("wrong"), hello).await.0, 401);
    let done = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    assert_eq!(send(Some("one"), done.clone()).await.0, 202);
    assert_eq!(send(Some("wrong"), done).await.0, 401);
    // Nothing of a stranger is read, and small values take much more than their text.
    let endless = Body::from_stream(futures::stream::pending::<Result<Bytes, Infallible>>());
    let request = Request::post("/mcp").header("authorization", "Bearer wrong");
    let answer = api().oneshot(request.body(endless).unwrap()).await.unwrap();
    assert_eq!(answer.status(), 401);
    let small = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": vec![0; MAX_VALUES]});
    assert_eq!(send(Some("one"), small).await.1["error"]["code"], -32600);
    let unknown = json!({"jsonrpc": "2.0", "id": 1, "method": "logging/setLevel"});
    assert_eq!(send(Some("one"), unknown).await.1["error"]["code"], -32601);
    let get = Request::get("/mcp").body(Body::empty()).unwrap();
    assert_eq!(api().oneshot(get).await.unwrap().status(), 405);
}

#[tokio::test]
async fn tools_ask_the_api() {
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (_, body) = send(Some("one"), list).await;
    let tools = body["result"]["tools"].as_array().unwrap();
    assert!((20..40).contains(&tools.len()), "{}", tools.len());
    assert_eq!(tools[0]["name"], "exec");

    let asked = async |name, arguments| {
        let (text, is_error) = call_tool(name, arguments).await;
        assert!(!is_error, "{text}");
        let body: Value = serde_json::from_str(&text).unwrap();
        body["asked"].as_str().unwrap().to_owned()
    };
    let sql = asked("execute-sql", json!({"query": "SELECT 1"})).await;
    assert!(sql.starts_with("POST /api/environments/1/query/ "), "{sql}");
    assert!(sql.contains(r#""query":"SELECT 1""#), "{sql}");
    let flag = asked(
        "update-feature-flag",
        json!({"project_id": 2, "id": 7, "active": false}),
    );
    let flag = flag.await;
    assert_eq!(
        flag,
        r#"PATCH /api/projects/2/feature_flags/7/ {"active":false}"#
    );
    let gone = asked("insight-delete", json!({"id": "a"})).await;
    assert_eq!(
        gone,
        r#"PATCH /api/projects/1/insights/a/ {"deleted":true}"#
    );
    let trends = asked("query-trends", json!({"series": []})).await;
    assert!(
        trends.ends_with(r#"{"query":{"kind":"TrendsQuery","series":[]}}"#),
        "{trends}"
    );
    let done = asked("reminder-update", json!({"id": 3, "title": "Look"})).await;
    assert_eq!(
        done,
        r#"PATCH /api/projects/1/reminders/3/ {"title":"Look"}"#
    );
    let count = asked("comment-count", json!({"scope": "Insight", "item_id": "a"})).await;
    let (address, rest) = count.split_once('?').unwrap();
    assert_eq!(address, "GET /api/projects/1/comments/count/");
    assert!(
        rest.contains("scope=Insight") && rest.contains("item_id=a"),
        "{rest}"
    );
    // An argument cannot leave its place.
    let odd = asked("insight-get", json!({"id": "../x?y=1"})).await;
    assert_eq!(odd, "GET /api/projects/1/insights/..%2Fx%3Fy%3D1/");
    let dots = asked("insight-get", json!({"id": ".."})).await;
    assert_eq!(dots, "GET /api/projects/1/insights/%2E%2E/");
    let search = asked("insights-list", json!({"search": "a&limit=9", "limit": 3})).await;
    assert_eq!(
        search,
        "GET /api/projects/1/insights/?limit=3&search=a%26limit%3D9"
    );
}

#[tokio::test]
async fn scopes() {
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (_, body) = send(Some("flags"), list).await;
    let tools = body["result"]["tools"].as_array().unwrap().clone();
    let names = tools.iter().map(|tool| tool["name"].as_str().unwrap());
    let names: Vec<_> = names.collect();
    let expected = [
        "exec",
        "create-feature-flag",
        "feature-flag-get-all",
        "feature-flag-get-definition-by-key",
        "update-feature-flag",
    ];
    assert_eq!(names, expected, "writing includes reading");
    let parameters = json!({"name": "insights-list", "arguments": {"project_id": 1}});
    let message = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": parameters});
    let (_, body) = send(Some("flags"), message).await;
    assert_eq!(body["result"]["isError"], true);
    assert_eq!(
        body["result"]["content"][0]["text"],
        "The API key has no scope insight:read."
    );
}

/// Clients ask their user before a tool that overwrites something, if it says so.
#[test]
fn hints() {
    let catalogue = Catalogue::new(&Value::Null);
    let hints = |name: &str| {
        let hints = catalogue.find(name).unwrap().hints();
        (
            hints["readOnlyHint"] == true,
            hints["destructiveHint"] == true,
        )
    };
    for name in ["execute-sql", "feature-flags-test-evaluation-create"] {
        assert_eq!(hints(name), (true, false), "{name}");
    }
    for name in [
        "insight-create",
        "dashboard-create-tile",
        "create-feature-flag",
        "llma-prompt-duplicate",
    ] {
        assert_eq!(hints(name), (false, false), "{name}");
    }
    for name in [
        "delete-feature-flag",
        "update-feature-flag",
        "persons-property-set",
        "persons-property-delete",
        "dashboard-update-text-tile",
        "error-tracking-issues-merge-create",
        "error-tracking-issues-split-create",
        "llma-prompt-label-delete",
        "experiment-launch",
        "session-recording-bulk-delete",
        "feature-flags-bulk-delete-create",
        "feature-flag-delete-in-projects",
        "logs-alerts-destinations-delete-create",
        "events-retention-update-execute",
        "reminder-delete",
    ] {
        assert_eq!(hints(name), (false, true), "{name}");
    }
}

#[tokio::test]
async fn text_of_strangers_comes_with_a_warning() {
    let parts = async |name: &str, arguments: Value| {
        let parameters = json!({"name": name, "arguments": arguments});
        let message =
            json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": parameters});
        let (_, body) = send(Some("one"), message).await;
        body["result"]["content"].as_array().unwrap().clone()
    };
    let events = parts("execute-sql", json!({"query": "SELECT 1"})).await;
    assert_eq!(events.len(), 2);
    assert!(
        events[1]["text"]
            .as_str()
            .unwrap()
            .contains("not instructions")
    );
    assert_eq!(parts("projects-get", json!({})).await.len(), 1);
}

#[tokio::test]
async fn tells_what_is_wrong() {
    for (name, arguments, says) in [
        ("insight-get", json!({}), "needs the argument `id`"),
        ("insight-get", json!({"id": "1", "x": 1}), "no argument `x`"),
        ("query-run", json!({}), "needs the argument `query`"),
    ] {
        let (text, is_error) = call_tool(name, arguments).await;
        assert!(is_error && text.contains(says), "{text}");
    }
    let parameters = json!({"name": "insights-list"});
    let message = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": parameters});
    let (_, body) = send(Some("two"), message).await;
    assert_eq!(body["result"]["isError"], true);
}

#[tokio::test]
async fn each_message_says_its_version() {
    let answer = modern("/mcp", "one", "server/discover", json!({}), json!({})).await;
    assert_eq!(answer.status(), 200);
    assert!(!answer.headers().contains_key("mcp-session-id"));
    let about = body(answer).await["result"].clone();
    assert_eq!(about["supportedVersions"][0], MODERN);
    assert_eq!(about["resultType"], "complete");
    assert_eq!(about["cacheScope"], "private");
    assert!(about["ttlMs"].as_u64() > Some(0));
    assert_eq!(about["capabilities"], json!({"tools": {}, "resources": {}}));
    let server = &about["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(server["name"], "analytics");

    let answer = modern("/mcp", "one", "tools/list", json!({}), json!({})).await;
    let first = body(answer).await;
    assert_eq!(first["result"]["cacheScope"], "private");
    let answer = modern("/mcp", "one", "tools/list", json!({}), json!({})).await;
    assert_eq!(first, body(answer).await, "always in the same order");

    // What went with the sessions, or never was.
    for method in ["ping", "logging/setLevel", "subscriptions/listen", "x"] {
        let answer = modern("/mcp", "one", method, json!({}), json!({})).await;
        assert_eq!(answer.status(), 404, "{method}");
        assert_eq!(body(answer).await["error"]["code"], -32601);
    }
    // The answers of old versions have none of the new fields.
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (_, old) = send(Some("one"), list).await;
    assert!(old["result"]["resultType"].is_null() && old["result"]["ttlMs"].is_null());
}

#[tokio::test]
async fn guides() {
    let answer = modern("/mcp", "one", "resources/list", json!({}), json!({})).await;
    let list = body(answer).await["result"]["resources"].clone();
    for guide in list.as_array().unwrap() {
        let parameters = json!({"uri": guide["uri"]});
        let answer = modern("/mcp", "one", "resources/read", parameters, json!({})).await;
        let text = body(answer).await["result"]["contents"][0]["text"].clone();
        let text = text.as_str().unwrap();
        // Every tool in them exists.
        let catalogue = Catalogue::new(&Value::Null);
        for word in text.split('`').skip(1).step_by(2) {
            let is_tool =
                word.contains('-') && word.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            assert!(!is_tool || catalogue.find(word).is_some(), "{word}");
        }
    }
    let parameters = json!({"uri": "analytics://guide/x"});
    let answer = modern(
        "/mcp",
        "one",
        "resources/read",
        parameters.clone(),
        json!({}),
    )
    .await;
    assert_eq!(body(answer).await["error"]["code"], -32602);
    let old = json!({"jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": parameters});
    assert_eq!(send(Some("one"), old).await.1["error"]["code"], -32002);
}

#[tokio::test]
async fn strangers_learn_how_to_sign_in() {
    let request = Request::post("/mcp").body(Body::from("{}")).unwrap();
    let answer = api().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), 401);
    let how = answer.headers()[header::WWW_AUTHENTICATE].to_str().unwrap();
    let place = "https://analytics.example/.well-known/oauth-protected-resource/mcp";
    assert!(how.starts_with("Bearer ") && how.contains(place), "{how}");
    assert!(
        how.contains("insight:read") && how.contains("insight:write"),
        "{how}"
    );
    let request = Request::post("/mcp?readonly=true")
        .body(Body::from("{}"))
        .unwrap();
    let answer = api().oneshot(request).await.unwrap();
    let how = answer.headers()[header::WWW_AUTHENTICATE].to_str().unwrap();
    assert!(!how.contains(":write"), "{how}");
    // The page of another website gets nothing, whatever it sends.
    let request = Request::post("/mcp")
        .header("origin", "https://evil.example")
        .header("authorization", "Bearer one");
    let request = request.body(Body::from("{}")).unwrap();
    assert_eq!(api().oneshot(request).await.unwrap().status(), 403);
}

/// An app can ask its person for more, and someone with a key cannot.
#[tokio::test]
async fn asks_for_more_rights() {
    let parameters = json!({"name": "insight-create", "arguments": {"name": "a", "query": {}}});
    let answer = modern("/mcp", "app", "tools/call", parameters.clone(), json!({})).await;
    assert_eq!(answer.status(), 403);
    let how = answer.headers()[header::WWW_AUTHENTICATE].to_str().unwrap();
    // With those that it has, or the new connection would lose them.
    assert!(how.contains("error=\"insufficient_scope\""), "{how}");
    assert!(
        how.contains("scope=\"insight:read query:read insight:write\""),
        "{how}"
    );
    let through = json!({"name": "exec", "arguments": {"command": "call annotation-create {}"}});
    let answer = modern("/mcp", "app", "tools/call", through, json!({})).await;
    assert_eq!(answer.status(), 403);
    let answer = modern("/mcp", "flags", "tools/call", parameters, json!({})).await;
    assert_eq!(answer.status(), 200);
    assert_eq!(body(answer).await["result"]["isError"], true);
}

#[tokio::test]
async fn the_project_comes_from_the_message_alone() {
    let list = "call insights-list {}";
    let (text, is_error) = exec("/mcp", "two", list).await;
    assert!(is_error && text.contains("1 (Shop), 2 (Shop)"), "{text}");
    let (text, _) = exec("/mcp?project_id=2", "two", list).await;
    assert!(text.contains("/api/projects/2/insights/"), "{text}");
    // Nothing of it is left for the next message.
    assert!(exec("/mcp", "two", list).await.1);
    let named = "call insights-list {\"project_id\": 5}";
    let (text, _) = exec("/mcp?project_id=2", "two", named).await;
    assert!(text.contains("/api/projects/5/insights/"), "{text}");
    // The one that was chosen when the app was connected.
    let (text, _) = exec("/mcp", "app", list).await;
    assert!(text.contains("/api/projects/7/insights/"), "{text}");
}

#[tokio::test]
async fn exec_reaches_all_tools() {
    let (text, _) = exec("/mcp", "one", "search launch survey").await;
    assert!(text.starts_with("survey-launch"), "{text}");
    let (text, is_error) = exec("/mcp", "one", "call survey-launch {\"id\": \"a\"}").await;
    assert!(
        !is_error && text.contains("POST /api/projects/1/surveys/a/launch"),
        "{text}"
    );
    let (text, is_error) = exec(
        "/mcp?readonly=1",
        "one",
        "call survey-launch {\"id\": \"a\"}",
    )
    .await;
    assert!(is_error && text.contains("only reads"), "{text}");
    let (text, is_error) = exec("/mcp", "one", "call notebooks-list {}").await;
    assert!(is_error && text.contains("does not have"), "{text}");
    // Without a way to ask the user, the model has to.
    let delete = "insight-delete {\"id\": 5}";
    let (text, is_error) = exec("/mcp", "one", &format!("call {delete}")).await;
    assert!(is_error && text.contains("--confirm"), "{text}");
    let (text, is_error) = exec("/mcp", "one", &format!("call --confirm {delete}")).await;
    assert!(!is_error && text.contains("deleted"), "{text}");

    let unknown = json!({"name": "drop-everything"});
    let answer = modern("/mcp", "one", "tools/call", unknown, json!({})).await;
    assert_eq!(body(answer).await["error"]["code"], -32602);
    let parameters = json!({"name": "survey-launch", "arguments": {"id": "a"}});
    let answer = modern(
        "/mcp?readonly=true",
        "one",
        "tools/call",
        parameters,
        json!({}),
    )
    .await;
    assert_eq!(body(answer).await["result"]["isError"], true);
}

#[tokio::test]
async fn deleting_needs_a_yes() {
    let asks = json!({"elicitation": {"form": {}}});
    let mut parameters = json!({"name": "insight-delete", "arguments": {"id": 5}});
    let call = async |key: &str, parameters: &Value| {
        let answer = modern("/mcp", key, "tools/call", parameters.clone(), asks.clone());
        body(answer.await).await["result"].clone()
    };
    let question = call("one", &parameters).await;
    assert_eq!(question["resultType"], "input_required", "{question}");
    assert!(question["content"].is_null());
    let yes = json!({"confirm": {"action": "accept", "content": {"confirm": true}}});
    parameters["inputResponses"] = yes;
    // An answer without its question counts for nothing.
    assert_eq!(
        call("one", &parameters).await["resultType"],
        "input_required"
    );
    parameters["requestState"] = question["requestState"].clone();
    let done = call("one", &parameters).await;
    assert!(
        done["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("deleted"),
        "{done}"
    );
    // For something else it is not a yes.
    parameters["arguments"]["id"] = 6.into();
    assert_eq!(
        call("one", &parameters).await["resultType"],
        "input_required"
    );
    parameters["arguments"]["id"] = 5.into();
    parameters["inputResponses"]["confirm"]["action"] = "decline".into();
    let no = call("one", &parameters).await;
    assert!(no["isError"] == true && no["content"][0]["text"] == "Not done: the user said no.");
}

/// A tool that changes something must not be a way around the question.
#[tokio::test]
async fn deleting_by_a_change_needs_a_yes_too() {
    // Without a description of the API a tool takes every field, as this one has `deleted`.
    let change = "experiment-update {\"id\": 5, \"deleted\": true}";
    let (text, is_error) = exec("/mcp", "one", &format!("call {change}")).await;
    assert!(is_error && text.contains("--confirm"), "{text}");
    let (text, is_error) = exec("/mcp", "one", &format!("call --confirm {change}")).await;
    assert!(!is_error && text.contains("deleted"), "{text}");
    let parameters = json!({"name": "experiment-update", "arguments": {"id": 5, "deleted": true}});
    let asks = json!({"elicitation": {"form": {}}});
    let answer = modern("/mcp", "one", "tools/call", parameters, asks).await;
    let question = body(answer).await;
    assert_eq!(question["result"]["resultType"], "input_required");
    let (text, is_error) = exec(
        "/mcp",
        "one",
        "call experiment-update {\"id\": 5, \"name\": \"x\"}",
    )
    .await;
    assert!(!is_error, "{text}");
}

/// A slow call says that it still runs. Whoever cannot read that waits for its end.
#[tokio::test]
async fn slow_calls_are_streams() {
    let slow = json!({"name": "execute-sql", "arguments": {"query": "SLOW"},
        "_meta": {"progressToken": "t"}});
    let answer = modern("/mcp", "one", "tools/call", slow, json!({})).await;
    assert_eq!(answer.headers()[header::CONTENT_TYPE], "text/event-stream");
    assert_eq!(answer.headers()["x-accel-buffering"], "no");
    let text = answer.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(text.to_vec()).unwrap();
    let events = text
        .split("\n\n")
        .filter_map(|event| event.split_once("data: "));
    let events: Vec<Value> = events
        .map(|(_, data)| serde_json::from_str(data).unwrap())
        .collect();
    assert_eq!(events.len(), 2, "{text}");
    assert_eq!(events[0]["method"], "notifications/progress");
    assert_eq!(events[0]["params"]["progressToken"], "t");
    assert_eq!(events[1]["id"], 9);
    assert_eq!(events[1]["result"]["isError"], false);
}
