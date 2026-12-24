//! Traces and prompts, against the lane's databases.
#![allow(clippy::unwrap_used)]

use app_core::context::Context;
use app_core::testing;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use chrono::{TimeDelta, Utc};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;
use uuid::Uuid;

struct Api {
    context: Context,
    router: Router,
    team: i64,
    foreign: i64,
}

impl Api {
    async fn start() -> Self {
        Self::with_test_accounts(json!([])).await
    }

    /// The first project has this filter for its own people.
    async fn with_test_accounts(filter: Value) -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let mut team = testing::new_team(&context).await;
        team.test_account_filters = filter;
        let foreign = testing::new_team(&context).await;
        let ids = (team.id.0, foreign.id.0);
        let context = testing::context_with(vec![team, foreign]);
        let router = app_ai::routes().split_for_parts().0;
        Self {
            router: router.with_state(context.clone()),
            context,
            team: ids.0,
            foreign: ids.1,
        }
    }

    async fn send(&self, auth: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/projects/{}/{path}", self.team))
            .header("content-type", "application/json");
        let request = match auth {
            "" => request,
            auth => request.header("authorization", auth),
        };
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

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let auth = format!("Test {}", self.team);
        self.send(&auth, method, path, body).await
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    async fn store(&self, team: i64, events: &[(Uuid, &str, &str, Value)]) {
        let start = Utc::now() - TimeDelta::hours(1);
        let row = |(n, (uuid, event, person, properties)): (usize, &(Uuid, &str, &str, Value))| {
            let time = start + TimeDelta::seconds(n as i64);
            let time = time.format("%Y-%m-%d %H:%M:%S%.6f").to_string();
            let row = json!({"team_id": team, "uuid": uuid, "event": event, "distinct_id": person,
                "timestamp": time, "created_at": time, "properties": properties.to_string(),
                "version": 1});
            format!("{row}\n")
        };
        let rows: String = events.iter().enumerate().map(row).collect();
        let insert = "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, \
            created_at, properties, version) FORMAT JSONEachRow";
        let insert = self.context.clickhouse.statement(insert);
        insert.insert(rows.into(), None).await.unwrap();
    }
}

fn generation(trace: &str, model: &str, cost: f64, more: Value) -> Value {
    let mut properties = json!({"$ai_trace_id": trace, "$ai_model": model, "$ai_provider": "openai",
        "$ai_total_cost_usd": cost, "$ai_input_tokens": 10, "$ai_output_tokens": "5",
        "$ai_latency": 1.5, "$ai_input": [{"role": "user", "content": "Hi"}]});
    let more = more.as_object().unwrap().clone();
    properties.as_object_mut().unwrap().extend(more);
    properties
}

#[tokio::test]
async fn traces() {
    let api = Api::start().await;
    let first = Uuid::new_v4();
    api.store(
        api.team,
        &[
            (
                first,
                "$ai_generation",
                "ann",
                generation(
                    "t1",
                    "gpt-4o",
                    0.25,
                    json!({"$ai_session_id": "s1", "$ai_parent_id": "span", "$ai_span_id": "g1",
                    "$ai_tools_called": "search,read"}),
                ),
            ),
            (
                Uuid::new_v4(),
                "$ai_span",
                "ann",
                json!({"$ai_trace_id": "t1", "$ai_span_id": "span",
                "$ai_parent_id": "t1", "$ai_span_name": "step", "$ai_latency": 2}),
            ),
            (
                Uuid::new_v4(),
                "$ai_trace",
                "ann",
                json!({"$ai_trace_id": "t1",
                "$ai_span_name": "Answer a question", "$ai_latency": 3}),
            ),
            (
                Uuid::new_v4(),
                "$ai_generation",
                "bob",
                generation(
                    "t2",
                    "claude-x",
                    1.0,
                    json!({"$ai_is_error": true, "$ai_error": {"message": "Overloaded 5"},
                    "$ai_error_normalized": "Overloaded <N>"}),
                ),
            ),
            (
                Uuid::new_v4(),
                "$ai_feedback",
                "ann",
                json!({"$ai_trace_id": "t1", "$ai_feedback_text": "Good"}),
            ),
            (
                Uuid::new_v4(),
                "$ai_metric",
                "ann",
                json!({"$ai_trace_id": "t1", "$ai_metric_name": "score", "$ai_metric_value": 5}),
            ),
            (
                Uuid::new_v4(),
                "$pageview",
                "ann",
                json!({"$ai_trace_id": "t1"}),
            ),
        ],
    )
    .await;
    let foreign = (
        Uuid::new_v4(),
        "$ai_generation",
        "eve",
        generation("t9", "gpt-4o", 9.0, json!({})),
    );
    api.store(api.foreign, std::slice::from_ref(&foreign)).await;

    let overview = api.get("ai/overview/").await;
    let totals = &overview["totals"];
    assert_eq!(
        (&totals["generations"], &totals["errors"]),
        (&json!(2), &json!(1)),
        "{overview}"
    );
    assert_eq!(
        (&totals["cost"], &totals["traces"]),
        (&json!(1.25), &json!(2))
    );
    assert_eq!(
        (&totals["input_tokens"], &totals["output_tokens"]),
        (&json!(20.0), &json!(10.0))
    );
    assert_eq!(
        overview["models"][0]["model"], "claude-x",
        "the most expensive first"
    );
    assert_eq!(overview["users"][1]["distinct_id"], "ann");
    assert_eq!(overview["errors"][0]["message"], "Overloaded <N>");
    assert_eq!(overview["errors"][0]["trace_id"], "t2");
    assert_eq!(overview["tools"].as_array().unwrap().len(), 2);
    let one = api.get("ai/overview/?model=gpt-4o").await;
    assert_eq!(one["totals"]["cost"], 0.25);
    let old = api
        .get("ai/overview?date_from=2020-01-01&date_to=2020-01-02")
        .await;
    assert_eq!(
        (&old["totals"]["generations"], &old["totals"]["latency_p95"]),
        (&json!(0), &Value::Null)
    );

    let ids = async |query: &str| -> Vec<String> {
        let page = api.get(&format!("ai/traces/?{query}")).await;
        let rows = page["results"].as_array().unwrap().clone();
        rows.iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids("").await, ["t2", "t1"]);
    assert_eq!(ids("sort=latency").await, ["t1", "t2"]);
    assert_eq!(ids("errors=true").await, ["t2"]);
    assert_eq!(ids("search=QUESTION").await, ["t1"]);
    assert_eq!(ids("user=ann&model=gpt-4o").await, ["t1"]);
    assert_eq!(ids("limit=1&offset=1").await, ["t1"]);

    let trace = api.get("ai/traces/t1/").await;
    let summary = &trace["trace"];
    assert_eq!(
        (&summary["name"], &summary["latency"]),
        (&json!("Answer a question"), &json!(3.0))
    );
    assert_eq!(
        (&summary["session_id"], &summary["events"]),
        (&json!("s1"), &json!(5))
    );
    let events = trace["events"].as_array().unwrap();
    assert_eq!(
        (&events[0]["span_id"], &events[0]["parent_id"]),
        (&json!("g1"), &json!("span"))
    );
    assert_eq!(events[0]["cost"], 0.25);
    let time = |key: &str| {
        let time = events[0][key].as_str().unwrap();
        time.parse::<chrono::DateTime<Utc>>().unwrap()
    };
    let took = time("timestamp") - time("started_at");
    assert_eq!(took.num_milliseconds(), 1500, "it is sent when it is over");
    let event = api.get(&format!("ai/events/{first}/")).await;
    assert_eq!(event["properties"]["$ai_input"][0]["content"], "Hi");

    let list = api.get("ai/events/?limit=1").await;
    assert_eq!(
        (&list["results"][0]["model"], &list["has_more"]),
        (&json!("claude-x"), &json!(true))
    );
    let feedback = api.get("ai/events/?event=$ai_feedback&trace_id=t1").await;
    assert_eq!(feedback["results"][0]["text"], "Good");
    let metric = api.get("ai/events/?event=$ai_metric").await;
    assert_eq!(metric["results"][0]["text"], "score: 5");
    let sessions = api.get("ai/sessions/").await;
    assert_eq!(sessions["results"].as_array().unwrap().len(), 1);
    let session = &sessions["results"][0];
    assert_eq!(
        (&session["id"], &session["cost"]),
        (&json!("s1"), &json!(0.25))
    );

    // Filters of the page. A trace that fits in one event keeps its numbers of all.
    assert_eq!(ids("sort=started&ascending=true").await, ["t1", "t2"]);
    assert_eq!(ids("session=s1").await, ["t1"]);
    assert_eq!(ids("tool=read").await, ["t1"]);
    assert_eq!(ids("error=Overloaded%20%3CN%3E").await, ["t2"]);
    assert_eq!(ids("error=other").await, [""; 0]);
    let named = "[%7B%22key%22:%22$ai_span_name%22,%22value%22:%5B%22step%22%5D,\
        %22operator%22:%22exact%22,%22type%22:%22event%22%7D]";
    let has = |name: &str, word: &str| {
        format!(
            "properties=[%7B%22key%22:%22{name}%22,%22value%22:%22{word}%22,\
             %22operator%22:%22icontains%22,%22type%22:%22event%22%7D]"
        )
    };
    assert_eq!(ids(&has("$ai_tools_called", "SEARCH")).await, ["t1"]);
    // The newest events have enough for the first page, but not for the second one.
    let long = format!("{}&date_from=-30d&limit=1", has("$ai_trace_id", "T"));
    assert_eq!(ids(&long).await, ["t2"]);
    assert_eq!(ids(&format!("{long}&offset=1")).await, ["t1"]);
    // The word is in the event, but in another property.
    assert_eq!(ids(&has("$ai_span_id", "SEARCH")).await, [""; 0]);
    let page = api.get(&format!("ai/traces/?properties={named}")).await;
    let one = &page["results"][0];
    assert_eq!((&one["id"], &one["events"]), (&json!("t1"), &json!(5)));
    assert_eq!(one["tools"], json!(["read", "search"]));
    let cheap = api.get("ai/events/?sort=cost&ascending=true").await;
    assert_eq!(cheap["results"][0]["model"], "gpt-4o");
    assert_eq!(cheap["results"][0]["tools"], json!(["search", "read"]));

    let users = api.get("ai/users/?sort=traces&ascending=true").await;
    assert_eq!(users["results"].as_array().unwrap().len(), 2);
    let users = api.get("ai/users/?limit=1").await;
    assert_eq!(
        (&users["results"][0]["distinct_id"], &users["has_more"]),
        (&json!("bob"), &json!(true))
    );
    let errors = api.get("ai/errors/").await;
    let error = &errors["results"][0];
    assert_eq!(
        (&error["message"], &error["generations"], &error["days"]),
        (&json!("Overloaded <N>"), &json!(1), &json!(1))
    );
    let tools = api.get("ai/tools/?sort=users").await;
    let tool = &tools["results"][0];
    assert_eq!(
        (&tool["tool"], &tool["calls"], &tool["alone"]),
        (&json!("read"), &json!(1), &json!(0.0))
    );
    let order = api.get("ai/tools/order/").await;
    let steps = order["results"].as_array().unwrap();
    let step = |before: Value, after: Value| json!({"before": before, "after": after, "count": 1, "traces": 1});
    for wanted in [
        step(Value::Null, json!("search")),
        step(json!("search"), json!("read")),
        step(json!("read"), Value::Null),
    ] {
        assert!(steps.contains(&wanted), "{wanted} in {order}");
    }
    assert_eq!(steps.len(), 3);
    let order = api
        .get("ai/tools/order/?tool=search&sort=traces&limit=1")
        .await;
    assert_eq!(order["results"].as_array().unwrap().len(), 1);
    assert_eq!(order["has_more"], true, "not the step from read to the end");
    let none = api.get("ai/tools/order/?tool=none").await;
    assert_eq!(none["results"], json!([]));
    let texts = api.get("ai/previews/?traces=[%22t1%22,%22t2%22]").await;
    assert_eq!(texts["results"].as_array().unwrap().len(), 2);
    assert_eq!(texts["results"][0]["input"], "Hi");
    let texts = api
        .get(&format!("ai/previews/?events=[%22{first}%22]&length=1"))
        .await;
    assert_eq!(texts["results"][0]["input"], "H");

    // Other projects, nobody, and wrong input.
    let own = format!("ai/events/{}/", foreign.0);
    for path in ["ai/traces/t9/", "ai/traces/none/", "ai/events/x/", &own] {
        assert_eq!(api.call("GET", path, Value::Null).await.0, 404, "{path}");
    }
    let stranger = format!("Test {}", api.foreign);
    for path in [
        "ai/overview/",
        "ai/traces/",
        "ai/traces/t1/",
        "ai/events/",
        "ai/sessions/",
        "ai/users/",
        "ai/errors/",
        "ai/tools/",
        "ai/tools/order/",
        "ai/previews/?traces=[%22t1%22]",
    ] {
        assert_eq!(
            api.send(&stranger, "GET", path, Value::Null).await.0,
            404,
            "{path}"
        );
        assert_eq!(
            api.send("", "GET", path, Value::Null).await.0,
            401,
            "{path}"
        );
    }
    for path in [
        "ai/traces/?sort=x",
        "ai/overview/?date_from=yesterdayish",
        "ai/traces/?limit=x",
        "ai/events/?event=$pageview",
        "ai/sessions/?offset=999999",
        "ai/users/?sort=x",
        "ai/traces/?properties=x",
        "ai/traces/?properties=%7B%7D",
        "ai/previews/",
        "ai/previews/?events=[%22x%22]",
    ] {
        assert_eq!(api.call("GET", path, Value::Null).await.0, 400, "{path}");
    }
}

#[tokio::test]
async fn without_the_own_people() {
    let staff = json!([{"key": "staff", "type": "event", "operator": "is_not_set", "value": "is_not_set"},
        {"key": "$ai_model", "type": "event", "operator": "exact", "value": ["it's", "gpt-4o"]}]);
    let api = Api::with_test_accounts(staff).await;
    let call = |trace: &str, person: &'static str, more: Value| {
        let mut more = more;
        more["$ai_session_id"] = json!(format!("s-{trace}"));
        let properties = generation(trace, "gpt-4o", 0.5, more);
        (Uuid::new_v4(), "$ai_generation", person, properties)
    };
    let events = [
        call("customer", "bob", json!({})),
        call("own", "ann", json!({"staff": "yes"})),
    ];
    api.store(api.team, &events).await;
    let names = async |path: &str, key: &str| -> Vec<String> {
        let page = api.get(path).await;
        let rows = page["results"].as_array().unwrap().clone();
        let mut names: Vec<_> = rows.iter().map(|row| row[key].to_string()).collect();
        names.sort();
        names
    };
    for (path, key, prefix) in [
        ("traces", "id", ""),
        ("events", "trace_id", ""),
        ("sessions", "id", "s-"),
    ] {
        let (customer, own) = (format!("\"{prefix}customer\""), format!("\"{prefix}own\""));
        let all = names(&format!("ai/{path}/"), key).await;
        assert_eq!(all, [customer.clone(), own], "{path}");
        let others = names(&format!("ai/{path}/?filter_test_accounts=true"), key).await;
        assert_eq!(others, [customer], "{path}");
    }
    let overview = api.get("ai/overview/?filter_test_accounts=true").await;
    assert_eq!(
        (&overview["totals"]["cost"], &overview["totals"]["users"]),
        (&json!(0.5), &json!(1))
    );
}

#[tokio::test]
async fn prompts() {
    let api = Api::start().await;
    let new =
        json!({"name": "greeting", "prompt": "Say hello to {{name}}.", "config": {"model": "m"}});
    let (status, prompt) = api.call("POST", "llm_prompts/", new.clone()).await;
    assert_eq!((status, &prompt["version"]), (201, &json!(1)), "{prompt}");
    // Another test may have made this user in an empty database.
    let author: String = sqlx::query_scalar("SELECT email FROM users WHERE id = 1")
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert_eq!(prompt["created_by"]["email"], author.as_str());
    let (status, error) = api.call("POST", "llm_prompts/", new).await;
    assert_eq!((status, &error["attr"]), (400, &json!("name")));

    let path = "llm_prompts/name/greeting/";
    let next = json!({"base_version": 1, "edits": [{"old": "hello", "new": "goodbye"}]});
    let (status, second) = api.call("PATCH", path, next.clone()).await;
    assert_eq!((status, &second["version"]), (200, &json!(2)), "{second}");
    assert_eq!(second["prompt"], "Say goodbye to {{name}}.");
    assert_eq!(second["config"]["model"], "m", "stays");
    assert_eq!(
        api.call("PATCH", path, next).await.0,
        409,
        "somebody was faster"
    );
    let cleared = json!({"base_version": 2, "config": null});
    let (status, third) = api.call("PATCH", path, cleared).await;
    assert_eq!((status, &third["config"]), (200, &Value::Null), "{third}");

    let (status, label) = api
        .call(
            "PUT",
            &format!("{path}labels/production/"),
            json!({"version": 1}),
        )
        .await;
    assert_eq!((status, &label["version"]), (200, &json!(1)));
    let labelled = api.get("llm_prompts/name/greeting/?label=production").await;
    assert_eq!(
        (&labelled["version"], &labelled["latest_version"]),
        (&json!(1), &json!(3))
    );
    assert_eq!(
        api.get("llm_prompts/name/greeting?version=2").await["version"],
        2
    );
    let all = api.get("llm_prompts/resolve/name/greeting/").await;
    assert_eq!(all["versions"].as_array().unwrap().len(), 3);
    assert_eq!(all["labels"][0]["name"], "production");
    assert_eq!(api.get("llm_prompts/").await["count"], 1);

    let (status, copy) = api
        .call(
            "POST",
            &format!("{path}duplicate/"),
            json!({"new_name": "other"}),
        )
        .await;
    assert_eq!((status, &copy["version"]), (201, &json!(1)));

    for (method, path, body) in [
        (
            "POST",
            "llm_prompts/",
            json!({"name": "a b", "prompt": "x"}),
        ),
        (
            "POST",
            "llm_prompts/",
            json!({"name": "new", "prompt": "x"}),
        ),
        ("POST", "llm_prompts/", json!({"name": "ok", "prompt": " "})),
        (
            "POST",
            "llm_prompts/",
            json!({"name": "ok", "prompt": "x", "config": [1]}),
        ),
        (
            "POST",
            "llm_prompts/",
            json!({"name": "ok", "prompt": "a\u{0}b"}),
        ),
        ("PATCH", path, json!({"base_version": 3})),
        (
            "PATCH",
            path,
            json!({"base_version": 3, "edits": [{"old": "nowhere", "new": ""}]}),
        ),
        (
            "PUT",
            "llm_prompts/name/greeting/labels/latest/",
            json!({"version": 1}),
        ),
        (
            "PUT",
            "llm_prompts/name/greeting/labels/Prod/",
            json!({"version": 1}),
        ),
        ("GET", "llm_prompts/name/greeting/?version=x", Value::Null),
    ] {
        let (status, answer) = api.call(method, path, body.clone()).await;
        assert_eq!(status, 400, "{method} {path} {body}: {answer}");
    }
    let unknown = api.call(
        "PUT",
        "llm_prompts/name/greeting/labels/x/",
        json!({"version": 9}),
    );
    assert_eq!(unknown.await.0, 404);

    let stranger = format!("Test {}", api.foreign);
    assert_eq!(api.send(&stranger, "GET", path, Value::Null).await.0, 404);
    assert_eq!(api.send("", "GET", path, Value::Null).await.0, 401);
    let reader = format!("Test {} readonly", api.team);
    assert_eq!(api.send(&reader, "GET", path, Value::Null).await.0, 200);
    let change = json!({"base_version": 3, "prompt": "x"});
    assert_eq!(api.send(&reader, "PATCH", path, change).await.0, 403);
    assert_eq!(
        api.send(&reader, "POST", &format!("{path}archive/"), Value::Null)
            .await
            .0,
        403
    );

    // SDKs use the address with `@current` and the token of the project.
    let current = async |auth: &str| {
        let token = format!("phc_test_{}", api.team);
        let uri = format!("/api/environments/@current/llm_prompts/name/greeting/?token={token}");
        let request = Request::get(uri).header("authorization", auth);
        let request = request.body(Body::empty()).unwrap();
        api.router
            .clone()
            .oneshot(request)
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    assert_eq!(current(&reader).await, 200);
    assert_eq!(current(&stranger).await, 404);

    assert_eq!(
        api.call("POST", &format!("{path}archive/"), Value::Null)
            .await
            .0,
        204
    );
    assert_eq!(api.call("GET", path, Value::Null).await.0, 404);
    let archived = api.get("llm_prompts/archived/").await;
    assert_eq!(
        (&archived[0]["name"], &archived[0]["version_count"]),
        (&json!("greeting"), &json!(3)),
        "{archived}"
    );
    let restore = format!("{path}restore/");
    assert_eq!(
        api.send(&reader, "POST", &restore, Value::Null).await.0,
        403
    );
    let (status, prompt) = api.call("POST", &restore, Value::Null).await;
    assert_eq!((status, &prompt["version"]), (200, &json!(3)), "{prompt}");
    assert_eq!(prompt["all_labels"], json!([]), "labels do not come back");
    assert_eq!(api.call("POST", &restore, Value::Null).await.0, 409);
    assert_eq!(api.get("llm_prompts/?created_by=1").await["count"], 2);
    assert_eq!(api.get("llm_prompts/?created_by=0").await["count"], 0);
    let archive = format!("{path}archive/");
    assert_eq!(api.call("POST", &archive, Value::Null).await.0, 204);
    let again = json!({"name": "greeting", "prompt": "x"});
    let (status, prompt) = api.call("POST", "llm_prompts/", again).await;
    assert_eq!(
        (status, &prompt["labels"]),
        (201, &json!([])),
        "the name is free again"
    );
}

#[tokio::test]
async fn a_prompt_comes_back_only_with_what_it_contains() {
    let api = Api::start().await;
    let tone = json!({"name": "tone", "prompt": "Be kind."});
    assert_eq!(api.call("POST", "llm_prompts/", tone.clone()).await.0, 201);
    let mail = json!({"name": "mail", "prompt": "Write. @@@prompt:name=tone|version=1@@@"});
    assert_eq!(api.call("POST", "llm_prompts/", mail).await.0, 201);
    // First the one that contains the other.
    for name in ["mail", "tone"] {
        let archive = format!("llm_prompts/name/{name}/archive/");
        assert_eq!(api.call("POST", &archive, Value::Null).await.0, 204);
    }
    let restore = "llm_prompts/name/mail/restore/";
    let (status, error) = api.call("POST", restore, Value::Null).await;
    assert_eq!(
        (status, &error["code"]),
        (400, &json!("reference_not_found"))
    );
    assert_eq!(
        api.call("GET", "llm_prompts/name/mail/", Value::Null)
            .await
            .0,
        404
    );
    let tone = "llm_prompts/name/tone/restore/";
    assert_eq!(api.call("POST", tone, Value::Null).await.0, 200);
    assert_eq!(api.call("POST", restore, Value::Null).await.0, 200);
}

#[tokio::test]
async fn long_lists_of_prompts() {
    let api = Api::start().await;
    // 30 prompts with 1 MB each, and one of them with 30 versions.
    let texts = "INSERT INTO ai_prompts (team_id, name, version, prompt, config) \
        SELECT $1, 'long-' || lpad(n::text, 2, '0'), v, to_jsonb('No ' || n || repeat('x', 999000)), '{\"a\": 1}' \
        FROM generate_series(1, 30) n CROSS JOIN generate_series(1, 30) v WHERE v = 1 OR n = 1";
    sqlx::query(texts)
        .bind(api.team)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let names = |page: &Value| -> Vec<String> {
        let rows = page["results"].as_array().unwrap().iter();
        rows.map(|one| one["name"].as_str().unwrap().to_owned())
            .collect()
    };

    let first = api.get("llm_prompts/").await;
    let shown = names(&first).len();
    assert!((16..30).contains(&shown), "{shown} texts of 1 MB");
    assert_eq!(first["count"], 30);
    assert_eq!(first["results"][0]["version"], 30);
    assert_eq!(first["results"][0]["config"]["a"], 1);
    let next = first["next"].as_str().unwrap();
    assert!(next.contains(&format!("offset={shown}")), "{next}");
    let rest = api.get(&format!("llm_prompts/?offset={shown}")).await;
    assert_eq!(names(&rest).len(), 30 - shown);
    assert_eq!(rest["next"], Value::Null);

    let none = api.get("llm_prompts/?content=none").await;
    assert_eq!((names(&none).len(), &none["next"]), (30, &Value::Null));
    let one = &none["results"][0];
    assert!(one.get("prompt").is_none() && one.get("prompt_preview").is_none());
    let some = api
        .get("llm_prompts/?content=preview&limit=2&offset=1&search=LONG-")
        .await;
    assert_eq!(names(&some), ["long-02", "long-03"]);
    assert_eq!(some["count"], 30);
    let preview = some["results"][0]["prompt_preview"].as_str().unwrap();
    assert!(preview.starts_with("No 2x") && preview.len() == 160);
    let by_text = api.get("llm_prompts/?content=none&search=no%207x").await;
    assert_eq!(names(&by_text), ["long-07"]);
    let nothing = api.get("llm_prompts/?content=none&search=%25%25").await;
    assert_eq!((&nothing["count"], names(&nothing).len()), (&json!(0), 0));
    let past = api.get("llm_prompts/?content=none&offset=50").await;
    assert_eq!((&past["count"], names(&past).len()), (&json!(30), 0));

    let detail = api.get("llm_prompts/resolve/name/long-01/").await;
    let versions = detail["versions"].as_array().unwrap();
    assert!((16..30).contains(&versions.len()), "{}", versions.len());
    assert_eq!(
        (&versions[0]["version"], &detail["has_more"]),
        (&json!(30), &json!(true))
    );

    let edits = vec![json!({"old": "No 2x", "new": "No 2x"}); 101];
    let path = "llm_prompts/name/long-02/";
    let many = json!({"base_version": 1, "edits": edits});
    let (status, error) = api.call("PATCH", path, many).await;
    assert_eq!((status, &error["attr"]), (400, &json!("edits")), "{error}");
    let some = json!({"base_version": 1, "edits": edits[..100]});
    assert_eq!(api.call("PATCH", path, some).await.0, 200);
}

#[tokio::test]
async fn prompts_in_prompts() {
    let api = Api::start().await;
    let make = async |name: &str, prompt: Value| {
        let new = json!({"name": name, "prompt": prompt});
        api.call("POST", "llm_prompts/", new).await
    };
    assert_eq!(make("tone", "Be kind.".into()).await.0, 201);
    let label = "llm_prompts/name/tone/labels/live/";
    assert_eq!(api.call("PUT", label, json!({"version": 1})).await.0, 200);
    let text = "@@@prompt:name=tone|label=live@@@ Help. @@@prompt:name=tone|version=1@@@";
    let (status, made) = make("helper", text.into()).await;
    assert_eq!((status, &made["prompt"]), (201, &json!(text)), "{made}");

    // Programs get the whole text, editors the reference.
    let path = "llm_prompts/name/helper/";
    let whole = api.get(path).await;
    assert_eq!(whole["prompt"], "Be kind. Help. Be kind.");
    let by_label = json!({"name": "tone", "version": 1, "label": "live"});
    assert_eq!(whole["resolved_references"][0], by_label);
    let raw = api.get(&format!("{path}?resolve=false")).await;
    assert_eq!(raw["prompt"], text);
    assert!(raw.get("resolved_references").is_none());
    let next = json!({"base_version": 1, "prompt": "Be short."});
    let tone = "llm_prompts/name/tone/";
    assert_eq!(api.call("PATCH", tone, next).await.0, 200);
    assert_eq!(api.call("PUT", label, json!({"version": 2})).await.0, 200);
    assert_eq!(api.get(path).await["prompt"], "Be short. Help. Be kind.");
    let detail = api.get("llm_prompts/resolve/name/tone/").await;
    let by = detail["referenced_by"].as_array().unwrap();
    assert_eq!(by.len(), 2, "{detail}");
    assert_eq!(
        by[0],
        json!({"name": "helper", "version": null, "label": "live"})
    );

    // What cannot be put together
    for (name, prompt, code) in [
        (
            "a",
            json!("@@@prompt:name=nobody|version=1@@@"),
            "reference_not_found",
        ),
        (
            "a",
            json!("@@@prompt:name=tone|version=9@@@"),
            "reference_version_not_found",
        ),
        (
            "a",
            json!("@@@prompt:name=tone|label=dev@@@"),
            "reference_label_not_found",
        ),
        (
            "a",
            json!("@@@prompt:name=a|version=1@@@"),
            "self_reference",
        ),
        (
            "a",
            json!("@@@prompt:name=helper|version=1@@@"),
            "nested_reference",
        ),
        (
            "a",
            json!([{"content": text}]),
            "reference_in_non_text_prompt",
        ),
    ] {
        let (status, error) = make(name, prompt).await;
        assert_eq!((status, &error["code"]), (400, &json!(code)), "{error}");
    }
    assert_eq!(
        make("other", "@@@prompt:name=tone@@@".into()).await.0,
        201,
        "no tag"
    );
    let circle = json!({"base_version": 2, "prompt": "@@@prompt:name=other|version=1@@@"});
    let (status, error) = api.call("PATCH", tone, circle).await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["code"], "referenced_prompt_cannot_reference");

    // What is in use stays
    for (method, path) in [
        ("POST", "llm_prompts/name/tone/archive/"),
        ("DELETE", label),
    ] {
        let (status, error) = api.call(method, path, Value::Null).await;
        assert_eq!(status, 409, "{path}");
        assert_eq!(error["referencing_prompts"], json!(["helper"]), "{error}");
    }
    let next = json!({"base_version": 1, "prompt": "Help."});
    assert_eq!(api.call("PATCH", path, next).await.0, 200);
    assert_eq!(api.call("DELETE", label, Value::Null).await.0, 204);
    let (status, error) = api
        .call("GET", &format!("{path}?version=1"), Value::Null)
        .await;
    assert_eq!(
        (status, &error["reference_name"]),
        (404, &json!("tone")),
        "{error}"
    );

    // Lists
    let list = api.get("llm_prompts/?search=KIND&content=preview").await;
    assert_eq!(list["count"], 0, "only the newest versions: {list}");
    let list = api.get("llm_prompts/?search=SHORT&content=preview").await;
    assert_eq!(list["results"][0]["prompt_preview"], "Be short.");
    assert!(list["results"][0].get("prompt").is_none());
    let page = api.get("llm_prompts/?limit=1&offset=1&content=none").await;
    assert_eq!(
        (&page["count"], &page["results"][0]["name"]),
        (&json!(3), &json!("other"))
    );
    assert_eq!(
        api.call("GET", "llm_prompts/?content=x", Value::Null)
            .await
            .0,
        400
    );
}
