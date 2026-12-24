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

/// Tools with PostHog's arguments, against the real endpoints.
async fn the_tools(ann: &Person, key: &str, trace: &str) {
    let ask = async |name: &str, arguments: Value| {
        let (text, failed) = ann.tool(key, name, arguments).await;
        assert!(!failed, "{name}: {text}");
        serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::from(text))
    };
    let refused = async |name: &str, arguments: Value, says: &str| {
        let (text, failed) = ann.tool(key, name, arguments).await;
        assert!(failed && text.contains(says), "{name}: {text}");
    };
    let week = json!({"date_from": "-7d"});
    let series = json!([{"kind": "EventsNode", "event": "$ai_generation"}]);

    // Queries, with their fields as arguments
    let trends = json!({"series": series, "dateRange": week});
    let answer = ask("query-trends", trends.clone()).await;
    assert_eq!(answer["results"][0]["count"], 1.0, "{answer}");
    let day = answer["results"][0]["days"].as_array().unwrap().last();
    let mut source = trends.clone();
    source["kind"] = "TrendsQuery".into();
    let actors = json!({"source": source, "day": day, "series": 0});
    let actors = ask("query-trends-actors", actors).await;
    assert!(actors.to_string().contains("someone"), "{actors}");
    let funnel = json!({"series": [series[0], series[0]], "date_range": week});
    let answer = ask("query-funnel", funnel).await;
    assert_eq!(answer["results"][0]["count"], 1, "{answer}");
    let overview = json!({"properties": [], "dateRange": week});
    assert!(ask("query-web-overview", overview).await["results"].is_array());
    let filtered = json!({"query": "SELECT count() FROM events WHERE {filters}",
        "filters": {"dateRange": week}});
    assert!(ask("execute-sql", filtered).await["results"][0][0].as_i64() > Some(1));
    refused("query-funnel", json!({}), "`series`").await;

    // Traces
    let traces = ask(
        "query-llm-traces-list",
        json!({"dateRange": week, "detail": "summary"}),
    );
    let traces = traces.await;
    assert_eq!(traces["results"][0]["id"], trace, "{traces}");
    let full = ask("query-llm-trace", json!({"traceId": trace})).await;
    assert!(full.to_string().contains("What is up?"), "{full}");
    let less = json!({"trace_id": trace, "detail": "summary"});
    let less = ask("query-llm-trace", less).await.to_string();
    assert!(
        !less.contains("What is up?") && less.contains("gpt-4o-mini"),
        "{less}"
    );
    let costs = ask("get-llm-total-costs-for-project", json!({"days": 3})).await;
    assert!(costs.to_string().contains("0.00045"), "{costs}");

    // What data there is. Definitions follow the events after a while.
    let events = json!({"query": {"kind": "events"}});
    until("the definitions", async || {
        let list = ask("read-data-schema", events.clone()).await.to_string();
        list.contains("$ai_generation").then_some(())
    })
    .await;
    for (query, expected) in [
        (
            json!({"kind": "event_properties", "event_name": "$ai_generation"}),
            "$ai_model",
        ),
        (
            json!({"kind": "event_property_values", "event_name": "$ai_generation",
            "property_name": "$ai_model"}),
            "gpt-4o-mini",
        ),
        (
            json!({"kind": "entity_properties", "entity": "person"}),
            "results",
        ),
        (json!({"kind": "actions"}), "results"),
    ] {
        let answer = ask("read-data-schema", json!({"query": query})).await;
        assert!(answer.to_string().contains(expected), "{query}: {answer}");
    }
    let planet = json!({"query": {"kind": "entity_properties", "entity": "planet"}});
    refused("read-data-schema", planet, "planet").await;
    refused("read-data-schema", json!({"query": {}}), "kind is events").await;
    let change = json!({"eventName": "$ai_generation", "data": {"description": "A call"}});
    ask("event-definition-update", change).await;
    let event = ask(
        "event-definition-get",
        json!({"eventName": "$ai_generation"}),
    )
    .await;
    assert_eq!(event["description"], "A call");
    refused(
        "event-definition-get",
        json!({"eventName": "nothing"}),
        "no event",
    )
    .await;
    let change = json!({"propertyName": "$ai_model", "data": {"description": "Which model"}});
    let property = ask("property-definition-update", change).await;
    assert_eq!(property["description"], "Which model", "{property}");
    let action = json!({"name": "Asked", "steps": [{"event": "$ai_generation"}]});
    let action = ask("action-create", action).await["id"].clone();
    let of_action = json!({"query": {"kind": "action_properties", "action_id": action}});
    let of_action = ask("read-data-schema", of_action).await;
    assert!(of_action.to_string().contains("$ai_model"), "{of_action}");
    ask("action-delete", json!({"id": action})).await;
    let note = json!({"content": "Release", "date_marker": "2026-01-01T00:00:00Z"});
    let note = ask("annotation-create", note).await["id"].clone();
    ask("annotation-delete", json!({"id": note})).await;

    // Insights and dashboards
    let dashboard = ask("dashboard-create", json!({"name": "AI"})).await["id"].clone();
    let insight = json!({"name": "Calls", "dashboards": [dashboard],
        "query": {"kind": "InsightVizNode", "source": source}});
    let insight = ask("insight-create", insight).await;
    let list = ask("insights-list", json!({"search": "Calls"})).await;
    assert_eq!(list["count"], 1, "{list}");
    for id in [&insight["id"], &insight["short_id"]] {
        let run = ask("insight-query", json!({"insightId": id})).await;
        assert_eq!(run["result"][0]["count"], 1.0, "{run}");
    }
    let renamed = json!({"id": insight["id"], "name": "All calls"});
    assert_eq!(ask("insight-update", renamed).await["name"], "All calls");
    let text = json!({"id": dashboard, "body": "# Notes"});
    let text = ask("dashboard-create-tile", text).await["id"].clone();
    let run = ask("dashboard-insights-run", json!({"id": dashboard})).await;
    let tiles = run["tiles"].as_array().unwrap();
    assert_eq!(tiles.len(), 2, "{run}");
    let chart = tiles.iter().find(|tile| tile["id"] != text).unwrap();
    assert_eq!(chart["insight"]["result"][0]["count"], 1.0, "{chart}");
    let order = json!({"id": dashboard, "tile_order": [text, chart["id"]]});
    ask("dashboard-reorder-tiles", order).await;
    ask(
        "dashboard-delete-tile",
        json!({"id": dashboard, "tile_id": text}),
    )
    .await;
    let left = ask("dashboard-get", json!({"id": dashboard, "basic": true})).await;
    assert_eq!(left["tiles"].as_array().unwrap().len(), 1, "{left}");
    ask("insight-delete", json!({"id": insight["id"]})).await;
    ask("dashboard-delete", json!({"id": dashboard})).await;
    refused("dashboard-get", json!({"id": dashboard}), "404").await;

    // Flags, people, cohorts and prompts
    let flag = ask(
        "feature-flag-get-definition-by-key",
        json!({"key": "from-mcp"}),
    )
    .await;
    assert_eq!(flag["active"], false, "{flag}");
    let missing = ask(
        "feature-flag-get-definition-by-key",
        json!({"key": "From-mcp"}),
    )
    .await;
    assert_eq!(missing["found"], false);
    let id = json!({"id": flag["id"]});
    assert_eq!(ask("feature-flag-enable", id.clone()).await["active"], true);
    assert_eq!(ask("feature-flag-disable", id).await["active"], false);
    let person = ask("persons-list", json!({"distinct_id": "someone"})).await;
    let person = person["results"][0]["id"].clone();
    ask(
        "persons-property-set",
        json!({"id": person, "key": "plan", "value": "pro"}),
    )
    .await;
    ask(
        "persons-property-delete",
        json!({"id": person, "unset": "plan"}),
    )
    .await;
    let cohort = json!({"name": "Everybody", "is_static": true});
    let cohort = ask("cohorts-create", cohort).await["id"].clone();
    assert_eq!(
        ask("cohorts-retrieve", json!({"id": cohort})).await["name"],
        "Everybody"
    );
    let sessions = json!({"date_from": "-1d", "order_direction": "DESC"});
    assert_eq!(
        ask("query-session-recordings-list", sessions).await["results"],
        json!([])
    );
    let label = json!({"prompt_name": "greeting", "label_name": "production", "version": 1});
    ask("llma-prompt-label-set", label).await;
    let got = json!({"prompt_name": "greeting", "label": "production"});
    assert_eq!(ask("llma-prompt-get", got.clone()).await["prompt"], "Hello");
    let label = json!({"prompt_name": "greeting", "label_name": "production"});
    ask("llma-prompt-label-delete", label).await;
    refused("llma-prompt-get", got, "404").await;
}

/// The tools for errors, from the SDK's event on.
async fn the_error_tools(ann: &Person, key: &str) {
    let ask = async |name: &str, arguments: Value| {
        let (text, failed) = ann.tool(key, name, arguments).await;
        assert!(!failed, "{name}: {text}");
        serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::from(text))
    };
    let failures = ["TypeError", "RangeError"].map(|kind| {
        json!({"event": "$exception", "distinct_id": "someone", "uuid": Uuid::now_v7(),
            "properties": {"$exception_list": [{"type": kind, "value": "x is not there"}]}})
    });
    let sent = json!({"api_key": ann.token, "batch": failures});
    let request = ann.http.post(format!("{}/batch/", ann.url)).json(&sent);
    assert_eq!(request.send().await.unwrap().status(), 200);
    let list = until("the issues", async || {
        let list = json!({"orderBy": "last_seen", "dateRange": {"date_from": "-1d"}});
        let list = ask("query-error-tracking-issues-list", list).await;
        let list = list["results"].as_array().unwrap().clone();
        (list.len() == 2).then_some(list)
    })
    .await;
    let (one, other) = (&list[0]["id"], &list[1]["id"]);
    let issue = ask("query-error-tracking-issue", json!({"issueId": one})).await;
    assert_eq!(&issue["id"], one, "{issue}");
    let events = json!({"issueId": one, "limit": 5});
    let events = ask("query-error-tracking-issue-events", events).await;
    assert!(events.to_string().contains("x is not there"), "{events}");
    ask(
        "error-tracking-issues-merge-create",
        json!({"id": one, "ids": [other]}),
    )
    .await;
    let done = json!({"id": one, "status": "resolved"});
    let done = ask("error-tracking-issues-partial-update", done).await;
    assert_eq!(done["status"], "resolved", "{done}");
    ask(
        "error-tracking-issues-assign-partial-update",
        json!({"id": one}),
    )
    .await;
    for (status, count) in [("active", 0), ("all", 1)] {
        let list = json!({"status": status, "order_direction": "ASC"});
        let list = ask("query-error-tracking-issues-list", list).await;
        assert_eq!(list["results"].as_array().unwrap().len(), count, "{list}");
    }
}

/// Messages of version 2026-07-28, each of which stands for itself.
async fn the_newest_protocol(ann: &Person, key: &str) {
    const VERSION: &str = "2026-07-28";
    let send = async |address: &str, method: &str, params: Value, name: Option<&str>| {
        let mut params = params;
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion": VERSION,
            "io.modelcontextprotocol/clientCapabilities": {"elicitation": {}}});
        let message = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let mut request = ann
            .http
            .post(format!("{}{address}", ann.url))
            .json(&message);
        request = request
            .header("mcp-protocol-version", VERSION)
            .header("mcp-method", method);
        if let Some(name) = name {
            request = request.header("mcp-name", name);
        }
        let request = request.header("accept", "application/json, text/event-stream");
        let answer = request.bearer_auth(key).send().await.unwrap();
        assert!(answer.headers().get("mcp-session-id").is_none());
        let status = answer.status().as_u16();
        (status, answer.json::<Value>().await.unwrap_or_default())
    };
    let (status, about) = send("/mcp", "server/discover", json!({}), None).await;
    assert_eq!(status, 200, "{about}");
    let versions = about["result"]["supportedVersions"].as_array().unwrap();
    assert!(versions.contains(&json!(VERSION)) && versions.contains(&json!("2025-06-18")));
    assert_eq!(about["result"]["resultType"], "complete");

    let names = async |address: &str| {
        let list = send(address, "tools/list", json!({}), None).await.1;
        let list = list["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{list}"));
        let list = list
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned());
        list.collect::<Vec<_>>()
    };
    let usual = names("/mcp").await;
    assert!(
        usual.len() < 40 && usual.contains(&"exec".to_owned()),
        "{usual:?}"
    );
    assert_eq!(usual, names("/mcp").await);
    assert!(names("/mcp?tools=all").await.len() > 150);
    let reads = names("/mcp?readonly=true&tools=all").await;
    // These names are those of PostHog, for tools that only read.
    let only_read = [
        "experiments-session-event-deltas-create",
        "experiment-metrics-recalculation-create",
        "feature-flags-test-evaluation-create",
        "feature-flags-user-blast-radius-create",
        "logs-alerts-simulate-create",
        "logs-facet-values-create",
        "logs-services-create",
    ];
    let changes: Vec<_> = reads
        .iter()
        .filter(|name| name.contains("delete") || name.contains("create"))
        .filter(|name| !only_read.contains(&name.as_str()))
        .collect();
    assert!(changes.is_empty(), "{changes:?}");

    // The headers must say what the body does.
    let params = json!({"name": "projects-get", "arguments": {}});
    let wrong = send("/mcp", "tools/call", params.clone(), Some("persons-list")).await;
    assert_eq!(
        (wrong.0, &wrong.1["error"]["code"]),
        (400, &json!(-32020)),
        "{}",
        wrong.1
    );
    let right = send("/mcp", "tools/call", params, Some("projects-get")).await;
    assert_eq!(right.0, 200, "{}", right.1);
    let gone = send("/mcp", "sampling/createMessage", json!({}), None).await;
    assert_eq!((gone.0, &gone.1["error"]["code"]), (404, &json!(-32601)));

    // Deleting asks the user first, and the answer counts only for the same thing.
    let made = ann.tool(
        key,
        "annotation-create",
        json!({"content": "Old",
        "date_marker": "2026-01-01T00:00:00Z"}),
    );
    let made: Value = serde_json::from_str(&made.await.0).unwrap();
    let delete = json!({"name": "annotation-delete", "arguments": {"id": made["id"]}});
    let ask = send(
        "/mcp",
        "tools/call",
        delete.clone(),
        Some("annotation-delete"),
    )
    .await
    .1;
    assert_eq!(ask["result"]["resultType"], "input_required", "{ask}");
    let question = ask["result"]["inputRequests"].as_object().unwrap();
    let (id, _) = question.iter().next().unwrap();
    let mut yes = delete;
    yes["requestState"] = ask["result"]["requestState"].clone();
    yes["inputResponses"] = json!({id: {"action": "accept", "content": {"confirm": true}}});
    let mut other = yes.clone();
    other["arguments"]["id"] = json!(made["id"].as_i64().unwrap() + 1);
    let other = send("/mcp", "tools/call", other, Some("annotation-delete"))
        .await
        .1;
    assert_eq!(other["result"]["resultType"], "input_required", "{other}");
    let done = send("/mcp", "tools/call", yes.clone(), Some("annotation-delete"))
        .await
        .1;
    assert_eq!(done["result"]["isError"], false, "{done}");
    // And once.
    let again = send("/mcp", "tools/call", yes, Some("annotation-delete"))
        .await
        .1;
    assert_eq!(again["result"]["resultType"], "input_required", "{again}");
}

/// The addresses that PostHog's own MCP server has, which are not those of our API.
async fn what_posthogs_server_asks(ann: &Person, key: &str) {
    let ask = async |method: &str, path: &str, body: Value| {
        let path = format!("{}/api/environments/{}/{path}", ann.url, ann.project);
        let request = ann
            .http
            .request(method.parse().unwrap(), path)
            .bearer_auth(key);
        let request = if body.is_null() {
            request
        } else {
            request.json(&body)
        };
        let answer = request.send().await.unwrap();
        (
            answer.status().as_u16(),
            answer.json::<Value>().await.unwrap_or_default(),
        )
    };
    let sql = json!({"args": {"query": "SELECT 1 AS one, 'a' AS two", "truncate": true}});
    let (status, answer) = ask("POST", "mcp_tools/execute_sql/", sql).await;
    assert_eq!(
        (status, &answer["success"]),
        (200, &json!(true)),
        "{answer}"
    );
    assert!(
        answer["content"]
            .as_str()
            .unwrap()
            .starts_with("one|two\n1|a"),
        "{answer}"
    );
    let sql = json!({"args": {"query": "SELEC 1"}});
    let (status, answer) = ask("POST", "mcp_tools/execute_sql/", sql).await;
    assert_eq!(
        (status, &answer["success"]),
        (200, &json!(false)),
        "{answer}"
    );
    let events = json!({"args": {"query": {"kind": "events"}}});
    let (_, answer) = ask("POST", "mcp_tools/read_taxonomy/", events).await;
    assert!(
        answer["content"].to_string().contains("$ai_generation"),
        "{answer}"
    );

    let flag = json!({"key": "for-compat", "active": false,
        "filters": {"groups": [{"properties": [], "rollout_percentage": 10}]}});
    let (status, flag) = ask("POST", "feature_flags/", flag).await;
    assert_eq!(status, 201, "{flag}");
    let flag = format!("feature_flags/{}", flag["id"]);
    let (status, answer) = ask("POST", &format!("{flag}/enable/"), json!({})).await;
    assert_eq!((status, &answer["active"]), (200, &json!(true)), "{answer}");
    for path in [
        "hog_functions/",
        "hog_function_templates/",
        "session_recording_playlists/",
        "error_tracking/grouping_rules/",
        "error_tracking/issues/tag_definitions/",
        "elements/stats/",
        "advanced_activity_logs/",
    ] {
        let (status, answer) = ask("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {answer}");
        assert!(answer["results"].is_array(), "{path}: {answer}");
    }
    // It was enabled in its second version.
    let (status, answer) = ask("GET", &format!("{flag}/versions/1/"), Value::Null).await;
    assert_eq!(
        (status, &answer["active"], &answer["is_historical"]),
        (200, &json!(false), &json!(true)),
        "{answer}"
    );

    // An alert on logs is made of an insight and an alert, and both go together.
    let alert = json!({"name": "Errors", "threshold_count": 5, "window_minutes": 15,
        "filters": {"severityLevels": ["error"]}});
    let (status, alert) = ask("POST", "logs/alerts/", alert).await;
    assert_eq!(
        (status, &alert["threshold_count"], &alert["state"]),
        (200, &json!(5), &json!("not_firing")),
        "{alert}"
    );
    let path = format!("logs/alerts/{}/", alert["id"].as_str().unwrap());
    let change = json!({"threshold_operator": "below"});
    let (_, changed) = ask("PATCH", &path, change).await;
    assert_eq!(
        (&changed["threshold_operator"], &changed["filters"]),
        (&json!("below"), &alert["filters"]),
        "{changed}"
    );
    let (_, list) = ask("GET", "logs/alerts/", Value::Null).await;
    assert_eq!(list["count"], 1, "{list}");
    let (status, events) = ask("GET", &format!("{path}events/"), Value::Null).await;
    assert_eq!(status, 200, "{events}");
    assert_eq!(ask("DELETE", &path, Value::Null).await.0, 200);
    assert_eq!(ask("GET", &path, Value::Null).await.0, 404);

    let about = json!({"query": {"kind": "TrendsQuery",
        "series": [{"kind": "EventsNode", "event": "$ai_generation"}]}});
    let (status, checks) = ask("POST", "insights/data_checks/", about).await;
    assert_eq!(status, 200, "{checks}");
    assert_eq!(checks["coverage"]["events_checked"], 1, "{checks}");
    let setup = json!({"target_event": "$ai_generation", "metric_event": "bought"});
    let (_, setup) = ask("POST", "experiments/setup_context/", setup).await;
    for part in [
        "team_defaults",
        "sdk_profile",
        "target_surface",
        "candidate_metric",
        "previous_experiments",
        "shared_metrics",
    ] {
        assert_eq!(setup[part]["status"], "ok", "{part}: {setup}");
    }
    assert_eq!(setup["target_surface"]["data"]["unique_persons"], 1);
    let (status, kept) = ask("POST", "events_retention/", json!({"retention_months": 12})).await;
    assert_eq!((status, &kept["retention_months"]), (200, &json!(12)));
    let forever = json!({"retention_months": null});
    assert!(ask("POST", "events_retention/", forever).await.1["retention_days"].is_null());
    for path in [
        "insights/trending/",
        "file_system/",
        "file_system/most_viewed/",
        "change_feed/",
        "comments/",
        "advanced_activity_logs/available_filters/",
        "events_retention/deletion_count/?retention_months=12",
        "web_analytics/weekly_digest/",
        "experiments/prompt_templates/",
    ] {
        let (status, answer) = ask("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {answer}");
    }

    // Reminders belong to a person, and their address names no project.
    let mine = async |method: &str, path: &str, body: Value| {
        let request = ann
            .http
            .request(method.parse().unwrap(), format!("{}{path}", ann.url));
        let answer = request.bearer_auth(key).json(&body).send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json::<Value>().await.unwrap_or_default())
    };
    let one = json!({"team": ann.project, "title": "Look", "recurrence_interval": "weekly"});
    let (status, one) = mine("POST", "/api/reminders/", one).await;
    assert_eq!(
        (status, &one["recurrence_interval"]),
        (200, &json!("weekly")),
        "{one}"
    );
    let path = format!("/api/reminders/{}/", one["id"].as_str().unwrap());
    let gone = json!({"team": ann.project, "deleted": true});
    assert_eq!(mine("PATCH", &path, gone).await.1["deleted"], true);
    let own = json!({"team": ann.project});
    assert_eq!(mine("GET", &path, own).await.0, 404);

    let (status, answer) = ask("GET", "notebooks/", Value::Null).await;
    assert_eq!(
        (status, &answer["code"]),
        (404, &json!("product_not_available"))
    );
}

/// What people made, by SQL, and only their own.
async fn the_system_tables(ann: &Person, eve: &Person) {
    let key = ann
        .key(&["query:read", "feature_flag:read", "project:read"])
        .await;
    let sql = async |person: &Person, key: &str, text: &str| {
        let (text, failed) = person
            .tool(key, "execute-sql", json!({"query": text}))
            .await;
        (
            serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::from(text)),
            failed,
        )
    };
    let names = "SELECT key, active FROM system.feature_flags WHERE key = 'from-mcp'";
    let (rows, failed) = sql(ann, &key, names).await;
    assert!(!failed, "{rows}");
    assert_eq!(rows["results"], json!([["from-mcp", false]]));
    let join = "SELECT count() FROM system.feature_flags AS f \
        JOIN system.feature_flags AS g ON f.id = g.id WHERE f.created_at > '2020-01-01'";
    let (rows, failed) = sql(ann, &key, join).await;
    assert!(
        !failed && rows["results"][0][0].as_i64() > Some(0),
        "{rows}"
    );
    let all = "SELECT * FROM system.information_schema.tables";
    let (rows, _) = sql(ann, &key, all).await;
    assert!(rows.to_string().contains("system.insights"), "{rows}");
    let (rows, failed) = sql(ann, &key, "SELECT id FROM system.insights").await;
    assert!(
        failed && rows.to_string().contains("insight:read"),
        "{rows}"
    );
    let foreign = eve.key(&["*"]).await;
    assert_eq!(sql(eve, &foreign, names).await.0["results"], json!([]));

    let all = ann.key(&["*"]).await;
    // An encrypted payload is not shown, not even sealed.
    let secret = json!({"key": "with-secret", "active": false, "is_remote_configuration": true,
        "has_encrypted_payloads": true,
        "filters": {"groups": [{"properties": [], "rollout_percentage": 100}],
            "payloads": {"true": "\"hidden\""}}});
    let url = format!("{}/api/projects/{}/feature_flags/", ann.url, ann.project);
    let made = ann.http.post(url).bearer_auth(&all).json(&secret);
    let made = made.send().await.unwrap();
    assert_eq!(made.status(), 201, "{}", made.text().await.unwrap());
    let text = "SELECT filters FROM system.feature_flags WHERE key = 'with-secret'";
    let (rows, failed) = sql(ann, &all, text).await;
    assert!(!failed, "{rows}");
    let filters = rows["results"][0][0].as_str().unwrap();
    assert!(
        filters.contains("groups") && !filters.contains("payloads"),
        "{filters}"
    );

    // Too much is said before it is all read.
    let url = format!("{}/api/projects/{}/dashboards/", ann.url, ann.project);
    let mut long = Vec::new();
    for number in 0..5 {
        let one = json!({"name": format!("long {number}"), "description": "x".repeat(10_000)});
        let made = ann.http.post(&url).bearer_auth(&all).json(&one);
        let made = made.send().await.unwrap();
        assert_eq!(made.status(), 201);
        let made: Value = made.json().await.unwrap();
        long.push(made["id"].clone());
    }
    let text = "SELECT description FROM system.dashboards";
    let (rows, failed) = sql(ann, &all, text).await;
    assert!(failed && rows.to_string().contains("too much"), "{rows}");
    for id in long {
        let gone = ann.http.patch(format!("{url}{id}/")).bearer_auth(&all);
        let gone = gone.json(&json!({"deleted": true})).send().await.unwrap();
        assert_eq!(gone.status(), 200);
    }

    // Each table, with all of its columns.
    let columns = "SELECT DISTINCT table_name FROM system.information_schema.columns \
        WHERE table_name LIKE 'system.%'";
    let (tables, _) = sql(ann, &all, columns).await;
    let tables = tables["results"].as_array().unwrap();
    assert!(tables.len() > 20, "{tables:?}");
    for table in tables {
        let text = format!("SELECT * FROM {} LIMIT 1", table[0].as_str().unwrap());
        let (rows, failed) = sql(ann, &all, &text).await;
        assert!(!failed, "{text}: {rows}");
    }
}

/// From nothing but the address to a tool, as an assistant does it.
async fn a_connected_app(ann: &Person) {
    let http = &ann.http;
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let answer = http
        .post(format!("{}/mcp", ann.url))
        .json(&hello)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 401);
    let how = answer.headers()["www-authenticate"]
        .to_str()
        .unwrap()
        .to_owned();
    let place = how.split("resource_metadata=\"").nth(1).unwrap();
    let place = place.split('"').next().unwrap();
    let resource: Value = http.get(place).send().await.unwrap().json().await.unwrap();
    assert_eq!(resource["resource"], format!("{}/mcp", ann.url));
    let issuer = resource["authorization_servers"][0].as_str().unwrap();
    let server = format!("{issuer}/.well-known/oauth-authorization-server");
    let server: Value = http.get(server).send().await.unwrap().json().await.unwrap();
    assert_eq!(server["issuer"], issuer);
    let endpoint = |name: &str| server[name].as_str().unwrap().to_owned();

    let back = "http://127.0.0.1:9/callback";
    let client = json!({"client_name": "Test", "redirect_uris": [back],
        "token_endpoint_auth_method": "none", "application_type": "native"});
    let client = http.post(endpoint("registration_endpoint")).json(&client);
    let client: Value = client.send().await.unwrap().json().await.unwrap();
    let client = client["client_id"].as_str().unwrap();
    // From RFC 7636, appendix B.
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    let decision = json!({"allow": true, "scopes": ["feature_flag:read"],
        "default_team": ann.project, "request": {"client_id": client, "redirect_uri": back,
            "response_type": "code", "code_challenge": challenge,
            "code_challenge_method": "S256", "resource": resource["resource"]}});
    let url = format!("{}/api/oauth/authorize/", ann.url);
    let decision = http.post(url).json(&decision).header("origin", &ann.url);
    let decided = decision.header("cookie", &ann.cookie).send().await.unwrap();
    let decided: Value = decided.json().await.unwrap();
    let url: reqwest::Url = decided["url"].as_str().unwrap().parse().unwrap();
    let code = url
        .query_pairs()
        .find(|(name, _)| name == "code")
        .unwrap()
        .1
        .into_owned();
    let form = format!(
        "grant_type=authorization_code&client_id={client}&code={code}&code_verifier={verifier}"
    );
    let token = http
        .post(endpoint("token_endpoint"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form);
    let token: Value = token.send().await.unwrap().json().await.unwrap();
    let token = token["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("{token}"));

    // The project was chosen on the page.
    let (flags, failed) = ann.tool(token, "feature-flag-get-all", json!({})).await;
    assert!(!failed && flags.contains("from-mcp"), "{flags}");
    // For more it has to ask again.
    let more = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "persons-list", "arguments": {}}});
    let more = http
        .post(format!("{}/mcp", ann.url))
        .json(&more)
        .bearer_auth(token);
    let more = more.send().await.unwrap();
    assert_eq!(more.status(), 403);
    let how = more.headers()["www-authenticate"].to_str().unwrap();
    assert!(
        how.contains("insufficient_scope") && how.contains("person:read"),
        "{how}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn from_the_sdk_to_the_assistant() {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.clone()),
        "DATA_DIR" | "LOG_NAME" => Some(data.path().to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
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
        (&json!(0.00045), &json!("agent"))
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

    the_tools(&ann, &all, trace).await;
    the_error_tools(&ann, &all).await;
    the_newest_protocol(&ann, &all).await;
    what_posthogs_server_asks(&ann, &all).await;
    the_system_tables(&ann, &eve).await;
    a_connected_app(&ann).await;

    // A refused event is not silent.
    let nobody = json!({"api_key": ann.token, "batch": [{"event": "$ai_generation"}]});
    let request = http.post(format!("{url}/i/v0/ai/batch/")).json(&nobody);
    assert_eq!(request.send().await.unwrap().status(), 400);
    let path = format!("/api/projects/{}/ingestion_warnings/?days=1", ann.project);
    let warning = until("the warning", async || {
        let (status, list) = ann.get(&path).await;
        assert_eq!(status, 200, "{list}");
        let list = list["results"].as_array().unwrap().clone();
        list.into_iter()
            .find(|one| one["type"] == "ai_event_refused")
    })
    .await;
    assert_eq!(warning["sample"]["event"], "$ai_generation", "{warning}");
    assert!(
        warning["sample"]["text"]
            .as_str()
            .unwrap()
            .contains("distinct_id")
    );

    // Only what the key may do.
    let flags = ann.key(&["feature_flag:read"]).await;
    let (_, list) = ann.mcp(&flags, "tools/list", json!({})).await;
    let tools = list["result"]["tools"].as_array().unwrap();
    // Two of the usual ones, and the one that finds the others.
    assert_eq!(tools.len(), 3, "{tools:?}");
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
