#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing::{FakeAuth, FakeTeams, context, new_team, seed};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use tower::ServiceExt;

struct Api {
    app: Router,
    context: Context,
    team: Team,
    other: Team,
}

impl Api {
    async fn new() -> Self {
        let mut context = context();
        seed(&context).await;
        let (team, other) = (new_team(&context).await, new_team(&context).await);
        let teams = [&team, &other].map(|team| Arc::new(team.clone()));
        let teams = Arc::new(FakeTeams(teams.to_vec()));
        context.auth = Arc::new(FakeAuth((*teams).clone()));
        context.teams = teams.clone();
        let database = Database::of(&context);
        let persons = context.persons.clone();
        let engine = Engine::new(
            context.postgres.clone(),
            database,
            teams,
            persons,
            1_000_000,
        );
        context.query = Arc::new(engine);
        let app = crate::routes().split_for_parts().0;
        Self {
            app: app.with_state(context.clone()),
            context,
            team,
            other,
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
            .uri(format!("/api/projects/{}/{path}", self.team.id))
            .header("content-type", "application/json");
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let request = request.body(Body::from(body.to_string())).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let auth = format!("Test {}", self.team.id);
        self.send(Some(&auth), method, path, body).await
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    async fn sql(&self, sql: &str) {
        let sql = sql.replace("$P", &self.team.project_id.to_string());
        let sql = sql.replace("$O", &self.other.project_id.to_string());
        let sql = sql.replace("$T", &self.team.id.to_string());
        let run = sqlx::raw_sql(AssertSqlSafe(sql));
        run.execute(&self.context.postgres).await.unwrap();
    }

    async fn denied(&self, method: &str, path: &str, body: Value) {
        let writes = method != "GET";
        for (auth, expected) in [
            (None, 401),
            (Some(format!("Test {}", self.other.id)), 404),
            (Some(format!("Test {} readonly", self.team.id)), 403),
        ] {
            if expected == 403 && !writes {
                continue;
            }
            let (status, _) = self.send(auth.as_deref(), method, path, body.clone()).await;
            assert_eq!(status, expected, "{method} {path}");
        }
    }
}

fn names(page: &Value) -> Vec<&str> {
    let results = page["results"].as_array().unwrap().iter();
    results.map(|row| row["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn definitions() {
    let api = Api::new().await;
    api.sql(
        "INSERT INTO event_definitions (project_id, name, last_seen_at) VALUES
             ($P, 'buy', now()), ($P, '$pageview', now()), ($P, 'buy_old', now() - interval '9 days'),
             ($P, 'never', NULL), ($O, 'theirs', now());
         INSERT INTO property_definitions (project_id, type, group_type_index, name, property_type)
             VALUES ($P, 1, NULL, 'amount', 'Numeric'), ($P, 1, NULL, '$browser', 'String'),
             ($P, 1, NULL, '$feature/x', 'String'), ($P, 2, NULL, 'email', 'String'),
             ($P, 3, 0, 'name', NULL), ($P, 3, 1, 'other', NULL), ($O, 1, NULL, 'theirs', NULL);
         INSERT INTO event_properties VALUES ($P, 'buy', 'amount')",
    )
    .await;
    let all = api.get("event_definitions/").await;
    assert_eq!(names(&all), ["$pageview", "buy", "buy_old", "never"]);
    assert_eq!(all["count"], 4);
    for (query, expected) in [
        ("search=BUY", &["buy", "buy_old"][..]),
        ("search=y_o", &["buy_old"]),
        ("event_type=event_posthog", &["$pageview"]),
        ("ordering=-name&limit=1", &["never"]),
        ("property=amount", &["buy"]),
        ("limit=2&offset=3", &["never"]),
    ] {
        let page = api.get(&format!("event_definitions?{query}")).await;
        assert_eq!(names(&page), expected, "{query}");
    }
    let next = api.get("event_definitions?limit=3").await["next"].clone();
    assert!(
        next.as_str()
            .unwrap()
            .ends_with("event_definitions?limit=3&offset=3")
    );

    for (query, expected) in [
        ("", &["$browser", "$feature/x", "amount"][..]),
        ("type=person", &["email"]),
        ("type=group&group_type_index=0", &["name"]),
        ("event_names=buy", &["amount", "$browser", "$feature/x"]),
        (
            "event_names=[%22buy%22]&filter_by_event_names=true",
            &["amount"],
        ),
        ("is_feature_flag=false&is_numerical=false", &["$browser"]),
        ("excluded_properties=amount,$browser", &["$feature/x"]),
        ("search=brow%20$", &["$browser"]),
        ("type=session&search=duration", &["$session_duration"]),
    ] {
        let page = api.get(&format!("property_definitions/?{query}")).await;
        assert_eq!(names(&page), expected, "{query}");
    }
    for wrong in [
        "property_definitions?type=group",
        "property_definitions?type=x",
        "event_definitions?ordering=x",
        "event_definitions?offset=-1",
    ] {
        assert_eq!(api.call("GET", wrong, Value::Null).await.0, 400, "{wrong}");
    }

    let id = all["results"][1]["id"].as_str().unwrap();
    let path = format!("event_definitions/{id}");
    let change = json!({"description": "Paid", "tags": [" Sales ", "sales"], "hidden": true});
    let (status, changed) = api.call("PATCH", &path, change.clone()).await;
    assert_eq!(
        (status, &changed["tags"], &changed["verified"]),
        (200, &json!(["sales"]), &json!(false))
    );
    assert_eq!(
        names(
            &api.get("event_definitions?exclude_hidden=true&search=buy")
                .await
        ),
        ["buy_old"]
    );
    assert_eq!(
        api.get("event_definitions/by_name?name=buy").await["description"],
        "Paid"
    );
    api.denied("PATCH", &path, change).await;
    api.denied("GET", "event_definitions", Value::Null).await;

    let amount = api.get("property_definitions?search=amount").await["results"][0]["id"].clone();
    let path = format!("property_definitions/{}", amount.as_str().unwrap());
    let (status, _) = api
        .call("PATCH", &path, json!({"property_type": "Money"}))
        .await;
    assert_eq!(status, 400);
    let (_, changed) = api
        .call("PATCH", &path, json!({"property_type": "String"}))
        .await;
    assert_eq!(
        (&changed["property_type"], &changed["is_numerical"]),
        (&json!("String"), &json!(false))
    );
    let (_, changed) = api
        .call("PATCH", &path, json!({"property_type": null}))
        .await;
    assert_eq!(changed["property_type"], Value::Null);
    api.denied("DELETE", &path, Value::Null).await;
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(api.call("GET", &path, Value::Null).await.0, 404);
}

#[tokio::test]
async fn values() {
    let api = Api::new().await;
    let team = api.team.id;
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let event = |name: &str, properties: Value| {
        json!({"team_id": team, "uuid": uuid::Uuid::new_v4(), "event": name, "distinct_id": "d",
            "timestamp": now, "created_at": now, "properties": properties.to_string(), "version": 1})
        .to_string()
    };
    let rows = [
        event(
            "a",
            json!({"$browser": "Chrome", "n": 5, "list": ["x", "y"]}),
        ),
        event("a", json!({"$browser": "Chrome", "list": ["y"]})),
        event("b", json!({"$browser": "Firefox", "odd ` 'name": true})),
    ];
    let insert = |table: &str, rows: &[String]| {
        let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
        let clickhouse = api.context.clickhouse.clone();
        let rows = rows.join("\n");
        async move {
            clickhouse
                .statement(sql)
                .insert(rows.into(), None)
                .await
                .unwrap()
        }
    };
    insert("events", &rows).await;
    let person = json!({"team_id": team, "id": uuid::Uuid::new_v4(), "version": 1,
        "properties": r#"{"plan":"pro"}"#, "created_at": now});
    insert("persons", &[person.to_string()]).await;
    let group = json!({"team_id": team, "type_index": 1, "group_key": "k", "version": 1,
        "properties": r#"{"size":12}"#, "created_at": now});
    insert("groups", &[group.to_string()]).await;
    for (path, expected) in [
        (
            "events/values?key=$browser",
            json!([["Chrome", 2], ["Firefox", 1]]),
        ),
        (
            "events/values/?key=$browser&value=fire",
            json!([["Firefox", 1]]),
        ),
        (
            "events/values?key=$browser&event_names=b",
            json!([["Firefox", 1]]),
        ),
        ("events/values?key=list", json!([["y", 2], ["x", 1]])),
        ("events/values?key=odd%20%60%20'name", json!([["true", 1]])),
        ("events/values?key=missing", json!([])),
        ("persons/values/?key=plan", json!([["pro", 1]])),
        (
            "groups/property_values?key=size&group_type_index=1",
            json!([["12", 1]]),
        ),
        (
            "groups/property_values?key=size&group_type_index=0",
            json!([]),
        ),
    ] {
        let found = api.get(path).await;
        let found = found["results"].as_array().unwrap().iter();
        let found: Vec<_> = found.map(|v| json!([v["name"], v["count"]])).collect();
        assert_eq!(json!(found), expected, "{path}");
    }
    assert_eq!(
        api.call("GET", "groups/property_values?key=a", Value::Null)
            .await
            .0,
        400
    );
    api.denied("GET", "events/values?key=a", Value::Null).await;
    api.denied("GET", "persons/values?key=a", Value::Null).await;
}

#[tokio::test]
async fn actions() {
    let api = Api::new().await;
    let steps = json!([{"event": "$autocapture", "selector": "a.buy > span", "text": "Buy",
        "text_matching": "contains"}, {"event": "$pageview", "url": "/pay",
        "properties": [{"key": "$browser", "value": "Chrome", "type": "event"}]}]);
    let new = json!({"name": " Buys ", "steps": steps, "tags": ["B", "a"]});
    api.denied("POST", "actions", new.clone()).await;
    let (status, action) = api.call("POST", "actions/", new.clone()).await;
    assert_eq!(
        (status, &action["name"], &action["tags"]),
        (201, &json!("Buys"), &json!(["a", "b"]))
    );
    assert_eq!(action["steps"], steps);
    let (status, error) = api.call("POST", "actions", new).await;
    assert_eq!((status, &error["code"]), (400, &json!("unique")));
    for wrong in [
        json!({"name": ""}),
        json!({}),
        json!({"name": "x", "steps": [{"event": "$autocapture", "selector": "a:hover"}]}),
        json!({"name": "x", "steps": [{"url": "a", "url_matching": "like"}]}),
        json!({"name": "x", "steps": [{"properties": [{"key": "a", "value": 1, "operator": "?"}]}]}),
        json!({"name": "x", "steps": 5}),
    ] {
        assert_eq!(
            api.call("POST", "actions", wrong.clone()).await.0,
            400,
            "{wrong}"
        );
    }
    let path = format!("actions/{}", action["id"]);
    let pin = json!({"pinned_at": "2026-01-01T00:00:00Z", "description": "All buys"});
    assert_eq!(api.call("PATCH", &path, pin).await.0, 200);
    let (status, copy) = api
        .call("POST", &format!("{path}/duplicate"), Value::Null)
        .await;
    assert_eq!(
        (status, &copy["name"], &copy["pinned_at"]),
        (201, &json!("Buys (copy)"), &Value::Null)
    );
    assert_eq!(
        names(&api.get("actions?search=buys").await),
        ["Buys", "Buys (copy)"]
    );
    api.denied("DELETE", &path, Value::Null).await;
    api.denied("GET", &path, Value::Null).await;
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(names(&api.get("actions/").await), ["Buys (copy)"]);
    let (_, back) = api.call("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(
        (&back["deleted"], &back["description"]),
        (&json!(false), &json!("All buys"))
    );
}

#[tokio::test]
async fn annotations() {
    let api = Api::new().await;
    api.sql(
        "INSERT INTO dashboards (id, team_id, name) VALUES ($T, $T, 'Board');
         INSERT INTO insights (id, team_id, short_id, name, query) VALUES ($T, $T, 'abc', 'Sales', '{}')",
    )
    .await;
    let mark = uuid::Uuid::new_v4().to_string();
    let note = |extra: Value| {
        let mut note = json!({"content": mark, "date_marker": "2026-01-05T10:00:00Z"});
        note.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        note
    };
    let id = api.team.id;
    api.denied("POST", "annotations", note(json!({}))).await;
    for (extra, scope) in [
        (json!({}), "project"),
        (json!({"scope": "organization"}), "organization"),
        (json!({"dashboard_item": id}), "dashboard_item"),
        (
            json!({"scope": "dashboard", "dashboard_id": id, "emoji": "🚀"}),
            "dashboard",
        ),
    ] {
        let (status, made) = api.call("POST", "annotations/", note(extra)).await;
        assert_eq!((status, &made["scope"]), (201, &json!(scope)), "{made}");
    }
    for wrong in [
        json!({"content": ""}),
        json!({"dashboard_item": 1}),
        json!({"scope": "dashboard"}),
        json!({"scope": "recording"}),
        json!({"date_marker": "x"}),
    ] {
        assert_eq!(
            api.call("POST", "annotations", note(wrong.clone())).await.0,
            400,
            "{wrong}"
        );
    }
    let count = async |query: &str| {
        let page = api.get(&format!("annotations?search={mark}&{query}")).await;
        page["count"].as_i64().unwrap()
    };
    assert_eq!(count("").await, 4);
    assert_eq!(count("scope=dashboard").await, 1);
    assert_eq!(count("date_from=2026-01-06T00:00:00Z").await, 0);
    assert_eq!(count(&format!("dashboard_item={id}")).await, 3);
    assert_eq!(
        count(&format!("dashboard_item=5&dashboard_id={id}")).await,
        3
    );
    let page = api
        .get(&format!("annotations?search={mark}&scope=dashboard_item"))
        .await;
    let row = &page["results"][0];
    assert_eq!(row["insight_name"], "Sales");
    let path = format!("annotations/{}", row["id"]);
    let (_, changed) = api.call("PATCH", &path, json!({"content": "New"})).await;
    assert_eq!(
        (&changed["content"], &changed["scope"]),
        (&json!("New"), &json!("dashboard_item"))
    );
    let (_, changed) = api.call("PATCH", &path, json!({"scope": "project"})).await;
    assert_eq!(changed["dashboard_item"], Value::Null);
    api.denied("PATCH", &path, json!({"content": "x"})).await;
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(api.call("GET", &path, Value::Null).await.0, 404);
}
