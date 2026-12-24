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

/// Each word is looked for by itself, so that nobody has to know how a name is written.
#[tokio::test]
async fn finds_each_word_of_a_name() {
    let api = Api::new().await;
    api.sql(
        "INSERT INTO event_definitions (project_id, name, last_seen_at) VALUES
             ($P, '$pageview', now()), ($P, 'viewed page', now()), ($P, 'page', now()),
             ($P, '100%_view', now());
         INSERT INTO property_definitions (project_id, type, name) VALUES
             ($P, 1, '$pageview_id'), ($P, 1, 'viewed page'), ($P, 1, 'page')",
    )
    .await;
    for (query, events, properties) in [
        (
            "page%20view",
            &["$pageview", "viewed page"][..],
            &["$pageview_id", "viewed page"][..],
        ),
        (
            "VIEW%20%20page%20",
            &["$pageview", "viewed page"],
            &["$pageview_id", "viewed page"],
        ),
        // Exactly this name comes first.
        ("viewed%20page", &["viewed page"], &["viewed page"]),
        (
            "page",
            &["page", "$pageview", "viewed page"],
            &["page", "$pageview_id", "viewed page"],
        ),
        ("%25_%20view", &["100%_view"], &[]),
        ("view%20nothing", &[], &[]),
    ] {
        for (kind, expected) in [("event", events), ("property", properties)] {
            let page = api.get(&format!("{kind}_definitions?search={query}")).await;
            assert_eq!(names(&page), expected, "{kind} {query}");
            assert_eq!(page["count"], expected.len(), "{kind} {query}");
        }
    }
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
        ("search=old%20buy", &["buy_old"]),
        ("search=buy%20page", &[]),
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
        ("exclude_core_properties=true", &["amount"]),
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
async fn counts_the_queries_of_an_event() {
    let api = Api::new().await;
    api.sql(
        "INSERT INTO event_definitions (project_id, name) VALUES ($P, 'buy'), ($P, 'other'), ($O, 'buy');
         INSERT INTO event_queries SELECT id, current_date - days, 10 FROM event_definitions,
             unnest(ARRAY[29, 30]) AS days WHERE project_id = $P AND name = 'buy'",
    )
    .await;
    let usage = async || {
        let page = api.get("event_definitions?ordering=name").await;
        let rows = page["results"].as_array().unwrap().iter();
        rows.map(|row| row["query_usage_30_day"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(usage().await, [10, 0]);
    let run = async |query: Value| {
        let request = serde_json::from_value(json!({"query": query})).unwrap();
        api.context.query.run(api.team.id, request).await
    };
    let sql = |query: &str| json!({"kind": "HogQLQuery", "query": query});
    // The second one comes from the cache, and `nothing` is no event of the project.
    let good = sql("SELECT count() FROM events WHERE event IN ('buy', 'nothing')");
    assert!(!run(good.clone()).await.unwrap().is_cached);
    assert!(run(good).await.unwrap().is_cached);
    assert!(
        run(sql("SELECT wrong FROM events WHERE event = 'other'"))
            .await
            .is_err()
    );
    api.context.query.save_usage().await;
    assert_eq!(usage().await, [11, 0]);
    let again = sql("SELECT count(), 1 FROM events WHERE event = 'buy'");
    run(again).await.unwrap();
    api.context.query.save_usage().await;
    // Nothing is counted twice.
    api.context.query.save_usage().await;
    assert_eq!(usage().await, [12, 0]);
    let days = "SELECT count(*) FROM event_queries q JOIN event_definitions d \
        ON d.id = q.event_definition_id WHERE d.project_id = $1";
    let days: i64 = sqlx::query_scalar(days)
        .bind(api.team.project_id)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap();
    assert_eq!(days, 2, "the day before the last 30 is gone");
}

#[tokio::test]
async fn events_have_an_owner_and_a_primary_property() {
    let api = Api::new().await;
    api.sql("INSERT INTO event_definitions (project_id, name) VALUES ($P, 'buy')")
        .await;
    let event = api.get("event_definitions").await["results"][0].clone();
    assert_eq!(
        (&event["owner"], &event["primary_property"]),
        (&Value::Null, &Value::Null)
    );
    let path = format!("event_definitions/{}", event["id"].as_str().unwrap());
    let change = json!({"owner": 1, "primary_property": " amount "});
    let (status, changed) = api.call("PATCH", &path, change).await;
    assert_eq!(status, 200, "{changed}");
    assert_eq!(
        (&changed["owner"]["email"], &changed["primary_property"]),
        (&json!("user1@example.com"), &json!("amount"))
    );
    // Whatever is not named stays.
    api.call("PATCH", &path, json!({"verified": true})).await;
    let event = api.get(&path).await;
    assert_eq!(
        (&event["owner"]["id"], &event["primary_property"]),
        (&json!(1), &json!("amount"))
    );
    for wrong in [
        json!({"owner": 99_999}),
        json!({"primary_property": "x".repeat(201)}),
    ] {
        assert_eq!(api.call("PATCH", &path, wrong).await.0, 400);
    }
    let none = json!({"owner": null, "primary_property": ""});
    let (_, event) = api.call("PATCH", &path, none).await;
    assert_eq!(
        (
            &event["owner"],
            &event["primary_property"],
            &event["verified"]
        ),
        (&Value::Null, &Value::Null, &json!(true))
    );
}

#[tokio::test]
async fn events_can_be_described_before_they_are_seen() {
    let api = Api::new().await;
    let new = json!({"name": " signed_up ", "description": "New account", "tags": ["Growth"]});
    api.denied("POST", "event_definitions", new.clone()).await;
    let (status, made) = api.call("POST", "event_definitions/", new.clone()).await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(
        (&made["name"], &made["tags"], &made["last_seen_at"]),
        (&json!("signed_up"), &json!(["growth"]), &Value::Null)
    );
    let (status, error) = api.call("POST", "event_definitions", new).await;
    assert_eq!((status, &error["code"]), (400, &json!("unique")));
    for name in ["", "  ", &"x".repeat(201)] {
        let answer = api.call("POST", "event_definitions", json!({"name": name}));
        assert_eq!(answer.await.0, 400, "{name}");
    }
}

#[tokio::test]
async fn many_definitions_change_at_once() {
    let api = Api::new().await;
    api.sql(
        "INSERT INTO event_definitions (project_id, name, tags) VALUES
             ($P, 'a', '{one}'), ($P, 'b', '{two}'), ($P, 'c', '{}'), ($O, 'theirs', '{secret}');
         INSERT INTO property_definitions (project_id, type, name, tags, verified)
             VALUES ($P, 1, 'x', '{one}', true), ($P, 1, 'y', '{}', false)",
    )
    .await;
    let ids = async |kind: &str| -> Vec<Value> {
        let page = api.get(&format!("{kind}?ordering=name")).await;
        let results = page["results"].as_array().unwrap().iter();
        results.map(|row| row["id"].clone()).collect()
    };
    let tags = async |kind: &str| -> Value {
        let page = api.get(&format!("{kind}?ordering=name")).await;
        let results = page["results"].as_array().unwrap().iter();
        results.map(|row| row["tags"].clone()).collect()
    };
    let events = ids("event_definitions").await;
    let path = "event_definitions/bulk_update/";
    let two = &events[..2];
    let add = json!({"ids": two, "tags_action": "add", "tags": ["Two"], "verified": true});
    api.denied("POST", path, add.clone()).await;
    let (status, done) = api.call("POST", path, add).await;
    assert_eq!((status, done), (200, json!({"updated": 2})));
    assert_eq!(
        tags("event_definitions").await,
        json!([["one", "two"], ["two"], []])
    );
    let verified = api
        .get("event_definitions?verified=true&ordering=name")
        .await;
    assert_eq!(names(&verified), ["a", "b"]);
    for (action, expected) in [
        ("remove", json!([["one"], [], []])),
        ("set", json!([["two"], ["two"], ["two"]])),
    ] {
        let body = json!({"ids": events, "tags_action": action, "tags": ["two"]});
        assert_eq!(api.call("POST", path, body).await.0, 200);
        assert_eq!(tags("event_definitions").await, expected, "{action}");
    }
    // Without an action the tags stay.
    let hide = json!({"ids": two, "hidden": true});
    assert_eq!(api.call("POST", path, hide).await.0, 200);
    let shown = api.get("event_definitions?exclude_hidden=true").await;
    assert_eq!(names(&shown), ["c"]);
    assert_eq!(tags("event_definitions").await[0], json!(["two"]));
    for wrong in [
        json!({"ids": []}),
        json!({"ids": two, "tags_action": "x"}),
        json!({"ids": "all"}),
    ] {
        let status = api.call("POST", path, wrong.clone()).await.0;
        assert!((400..500).contains(&status), "{wrong}");
    }
    assert_eq!(
        api.get("event_definitions/tags").await,
        json!({"results": ["two"]})
    );
    api.denied("GET", "event_definitions/tags", Value::Null)
        .await;

    for (query, expected) in [
        ("verified=true", &["x"][..]),
        ("verified=false", &["y"]),
        ("tags=one", &["x"]),
        ("ordering=-name", &["y", "x"]),
    ] {
        let page = api.get(&format!("property_definitions?{query}")).await;
        assert_eq!(names(&page), expected, "{query}");
    }
    let body = json!({"ids": ids("property_definitions").await, "tags_action": "add",
        "tags": ["new"]});
    let path = "property_definitions/bulk_update";
    assert_eq!(api.call("POST", path, body).await.1["updated"], 2);
    assert_eq!(
        api.get("property_definitions/tags/").await,
        json!({"results": ["new", "one"]})
    );
    assert_eq!(
        api.call("GET", "property_definitions?ordering=x", Value::Null)
            .await
            .0,
        400
    );
}

#[tokio::test]
async fn shows_what_uses_an_event() {
    let api = Api::new().await;
    api.sql(
        r#"INSERT INTO event_definitions (project_id, name) VALUES ($P, 'buy');
         INSERT INTO insights (team_id, short_id, name, query, deleted_at) VALUES
             ($T, 'a', 'Series', '{"kind":"InsightVizNode","source":{"kind":"TrendsQuery",
                 "series":[{"kind":"EventsNode","event":"buy"}]}}', NULL),
             ($T, 'b', 'Another', '{"kind":"InsightVizNode","source":{"kind":"TrendsQuery",
                 "series":[{"kind":"EventsNode","event":"view","custom_name":"buy"}]}}', NULL),
             ($T, 'c', 'SQL', '{"kind":"DataVisualizationNode","source":{"kind":"HogQLQuery",
                 "query":"SELECT count() FROM events WHERE event = ''buy''"}}', NULL),
             ($T, 'd', 'Retention', '{"source":{"kind":"RetentionQuery","retentionFilter":
                 {"targetEntity":{"id":"buy","type":"events"}}}}', NULL),
             ($T, 'e', 'Gone', '{"source":{"series":[{"kind":"EventsNode","event":"buy"}]}}', now());
         INSERT INTO actions (project_id, name, steps) VALUES
             ($P, 'Buys', '[{"event":"buy"}]'), ($P, 'Views', '[{"event":"view"}]');
         INSERT INTO destinations (team_id, name, template_id, filters) VALUES
             ($T, 'Hook', 'webhook', '{"events":[{"id":"buy","type":"events"}]}'),
             ($T, 'All', 'webhook', '{}');
         INSERT INTO cohorts (project_id, name, filters) VALUES ($P, 'Buyers',
             '{"properties":{"type":"AND","values":[{"type":"behavioral","key":"buy",
                 "event_type":"events","value":"performed_event"}]}}')"#,
    )
    .await;
    let all = api.get("event_definitions/by_name?name=buy").await;
    let path = format!(
        "event_definitions/{}/references",
        all["id"].as_str().unwrap()
    );
    let found = api.get(&path).await;
    let mut found: Vec<String> = { found["results"].as_array().unwrap().iter() }
        .map(|row| {
            format!(
                "{} {}",
                row["type"].as_str().unwrap(),
                row["name"].as_str().unwrap()
            )
        })
        .collect();
    found.sort();
    let expected = [
        "action Buys",
        "cohort Buyers",
        "destination Hook",
        "insight Retention",
        "insight SQL",
        "insight Series",
    ];
    assert_eq!(found, expected);
    api.denied("GET", &path, Value::Null).await;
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
            "events/values?key=$browser&event_name=b",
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
    assert_eq!(count("").await, 3);
    // Undo.
    api.denied("PATCH", &path, json!({"deleted": false})).await;
    let (status, back) = api.call("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!((status, &back["content"]), (200, &json!("New")));
    // Also days later, and when another one was deleted. After 30 days the clean-up of the
    // accounts removes it for good, which has a test there.
    let id = row["id"].as_i64().unwrap();
    assert_eq!(api.call("DELETE", &path, Value::Null).await.0, 204);
    api.sql(&format!(
        "UPDATE annotations SET deleted_at = now() - interval '20 days' WHERE id = {id}"
    ))
    .await;
    let other = api.get(&format!("annotations?search={mark}")).await["results"][0]["id"].clone();
    api.call("DELETE", &format!("annotations/{other}"), Value::Null)
        .await;
    let (status, _) = api.call("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn ingestion_warnings() {
    let api = Api::new().await;
    let (team, other) = (api.team.id, api.other.id);
    api.sql(&format!(
        "INSERT INTO ingestion_warnings (team_id, day, type, count, sample, last_seen_at)
         SELECT team, (now() AT TIME ZONE 'UTC')::date - ago, type, count, sample::jsonb,
             now() - make_interval(days => ago)
         FROM (VALUES
             ({team}, 0, 'client_clock_wrong', 2, '{{\"uuid\":\"b\",\"batch\":\"x\"}}'),
             ({team}, 2, 'client_clock_wrong', 3, '{{\"uuid\":\"a\"}}'),
             ({team}, 1, 'invalid_group_set', 1, '{{}}'),
             ({team}, 40, 'group_key_too_long', 1, '{{}}'),
             ({other}, 0, 'group_type_too_long', 1, '{{}}')
         ) AS v (team, ago, type, count, sample)"
    ))
    .await;
    let found = api.get("ingestion_warnings/?days=3").await;
    let found = found["results"].as_array().unwrap();
    let short: Vec<_> = found
        .iter()
        .map(|w| json!([w["type"], w["count"], w["per_day"], w["sample"]]))
        .collect();
    assert_eq!(
        json!(short),
        json!([
            ["client_clock_wrong", 5, [3, 0, 2], {"uuid": "b"}],
            ["invalid_group_set", 1, [0, 1, 0], {}],
        ])
    );
    let all = api.get("ingestion_warnings?days=90").await;
    assert_eq!(all["results"].as_array().unwrap().len(), 3);
    for days in ["0", "91", "x"] {
        let path = format!("ingestion_warnings?days={days}");
        assert_eq!(api.call("GET", &path, Value::Null).await.0, 400, "{days}");
    }
    api.denied("GET", "ingestion_warnings", Value::Null).await;
}

#[tokio::test]
async fn a_filter_is_tried_before_it_drops_events() {
    let api = Api::new().await;
    let now = chrono::Utc::now();
    let row = |team: app_core::ids::TeamId, n: i64, event: &str, id: &str, arrived: i64| {
        let time = |hours: i64| {
            let time = now - chrono::Duration::hours(hours);
            time.format("%Y-%m-%d %H:%M:%S").to_string()
        };
        json!({"team_id": team, "uuid": format!("0197c5a0-0000-7000-8000-{n:012}"),
            "event": event, "distinct_id": id, "timestamp": time(arrived + 48),
            "created_at": time(arrived), "version": 1, "properties": "{}"})
        .to_string()
    };
    let rows = [
        row(api.team.id, 1, "noise", "ann", 1),
        row(api.team.id, 2, "noise", "robot-7", 2),
        row(api.team.id, 3, "sale", "it's a \\robot-8", 3),
        row(api.team.id, 4, "sale", "ann", 4),
        // Arrived earlier, or elsewhere.
        row(api.team.id, 5, "noise", "ann", 30),
        row(api.other.id, 6, "noise", "ann", 1),
    ];
    let insert = "INSERT INTO events FORMAT JSONEachRow";
    let insert = api.context.clickhouse.statement(insert);
    insert.insert(rows.join("\n").into(), None).await.unwrap();

    let one = |field: &str, operator: &str, value: &str| json!({"type": "condition", "field": field, "operator": operator, "value": value});
    let path = "event_filter/try/";
    let noise = one("event_name", "exact", "noise");
    let robots = one("distinct_id", "contains", "robot-");
    for (filter, dropped, events) in [
        (noise.clone(), 2, json!([["noise", 2, 2]])),
        (robots.clone(), 2, json!([["noise", 2, 1], ["sale", 2, 1]])),
        (
            json!({"type": "or", "children": [noise, robots]}),
            3,
            json!([["noise", 2, 2], ["sale", 2, 1]]),
        ),
        (
            json!({"type": "and", "children": [noise, robots]}),
            1,
            json!([["noise", 2, 1]]),
        ),
        (
            json!({"type": "not", "child": noise}),
            2,
            json!([["sale", 2, 2]]),
        ),
        (
            one("distinct_id", "exact", "it's a \\robot-8"),
            1,
            json!([["sale", 2, 1]]),
        ),
        (one("event_name", "exact", "nothing"), 0, json!([])),
    ] {
        let (status, body) = api.call("POST", path, json!({"filter": filter})).await;
        assert_eq!(status, 200, "{filter}: {body}");
        assert_eq!(
            (&body["total"], &body["dropped"]),
            (&json!(4), &json!(dropped)),
            "{filter}"
        );
        let found: Vec<_> = body["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| json!([one["event"], one["total"], one["dropped"]]))
            .collect();
        assert_eq!(json!(found), events, "{filter}");
    }
    let many: Vec<_> = (0..101)
        .map(|n| one("event_name", "exact", &n.to_string()))
        .collect();
    for wrong in [
        Value::Null,
        json!({"type": "or", "children": []}),
        one("event_name", "exact", ""),
        one("event_name", "exact", &"x".repeat(15_001)),
        json!({"type": "or", "children": many}),
    ] {
        let (status, body) = api.call("POST", path, json!({"filter": wrong})).await;
        assert_eq!((status, &body["attr"]), (400, &json!("filter")), "{body}");
    }
    let body = json!({"filter": noise});
    assert_eq!(api.send(None, "POST", path, body.clone()).await.0, 401);
    let other = format!("Test {}", api.other.id);
    assert_eq!(api.send(Some(&other), "POST", path, body).await.0, 404);
}

#[tokio::test]
async fn stored_events() {
    let api = Api::new().await;
    let (team, other) = (api.team.id, api.other.id);
    api.sql(
        "INSERT INTO persons (team_id, uuid, properties, version, created_at)
             VALUES ($T, '0197c5a0-0000-7000-8000-0000000000aa', '{\"email\": \"a@example.com\", \"age\": 5}', 1, now());
         INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
             SELECT team_id, 'it''s a', id, 1 FROM persons WHERE team_id = $T",
    )
    .await;
    let person = "0197c5a0-0000-7000-8000-0000000000aa";
    let now = chrono::Utc::now();
    let uuid = |n: i64| format!("0197c5a0-0000-7000-8000-{n:012}");
    let row = |team: app_core::ids::TeamId, n: i64, id: &str, minutes: i64| {
        let time = now - chrono::Duration::minutes(minutes);
        let time = time.format("%Y-%m-%d %H:%M:%S.250000").to_string();
        json!({"team_id": team, "uuid": uuid(n), "event": if n % 2 == 0 { "even" } else { "odd" },
            "distinct_id": id, "timestamp": time, "created_at": time, "version": 1,
            "properties": json!({"n": n}).to_string(), "person_id": if id == "b" { uuid(999) } else { person.into() },
            "elements_chain": if n == 1 { "a.x:href=\"/\"" } else { "" }})
        .to_string()
    };
    let rows = [
        row(team, 1, "it's a", 1),
        // Both at the same moment.
        row(team, 2, "it's a", 2),
        row(team, 3, "it's a", 2),
        row(team, 4, "b", 3),
        row(team, 5, "b", 3 * 1440),
        row(other, 6, "b", 1),
    ];
    let insert = "INSERT INTO events FORMAT JSONEachRow";
    let insert = api.context.clickhouse.statement(insert);
    insert.insert(rows.join("\n").into(), None).await.unwrap();
    let numbers = |page: &Value| -> Vec<i64> {
        let events = page["results"].as_array().unwrap().iter();
        events
            .map(|event| event["properties"]["n"].as_i64().unwrap())
            .collect()
    };
    let id = {
        let sql = "SELECT id FROM persons WHERE team_id = $1";
        let id = sqlx::query_scalar::<_, i64>(sql).bind(team);
        id.fetch_one(&api.context.postgres).await.unwrap()
    };
    let old = now - chrono::Duration::days(2);
    let old = old.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    for (query, expected) in [
        ("".to_owned(), vec![1, 3, 2, 4]),
        ("?limit=&offset=1&event=".into(), vec![3, 2, 4]),
        ("?event=even".into(), vec![2, 4]),
        ("?distinct_id=it%27s%20a&orderBy=[%22timestamp%22]".into(), vec![2, 3, 1]),
        (format!("?person_id={person}"), vec![1, 3, 2]),
        (format!("?person_id={id}"), vec![1, 3, 2]),
        ("?person_id=0".into(), vec![]),
        ("?limit=0".into(), vec![]),
        ("?after=-30d".into(), vec![1, 3, 2, 4, 5]),
        (format!("?before={old}"), vec![5]),
        (
            "?properties=[{%22key%22:%22n%22,%22value%22:3,%22operator%22:%22gte%22,%22property_type%22:%22x%22}]".into(),
            vec![3, 4],
        ),
    ] {
        let page = api.get(&format!("events/{query}")).await;
        assert_eq!(numbers(&page), expected, "{query}");
    }
    // Every event once, also two of the same moment.
    let mut page = api.get("events?limit=2&after=-30d").await;
    let mut seen = numbers(&page);
    while let Some(next) = page["next"].as_str() {
        let (_, path) = next.split_once(&format!("/projects/{team}/")).unwrap();
        page = api.get(path).await;
        seen.extend(numbers(&page));
    }
    assert_eq!(seen, [1, 3, 2, 4, 5]);

    let one = api
        .get(&format!("events/{}/?include_person=true", uuid(1)))
        .await;
    assert_eq!(
        (&one["id"], &one["event"]),
        (&json!(uuid(1)), &json!("odd"))
    );
    assert_eq!(
        one["person"],
        json!({"is_identified": false, "distinct_ids": ["it's a"], "properties": {"email": "a@example.com"}})
    );
    assert_eq!(one["elements"][0]["href"], "/");
    assert!(
        one["timestamp"]
            .as_str()
            .unwrap()
            .ends_with(".250000+00:00"),
        "{one}"
    );
    let bare = api.get(&format!("events/{}", uuid(5))).await;
    assert_eq!(bare["person"], Value::Null);

    for (path, expected) in [
        (format!("events/{}", uuid(6)), 404),
        ("events/x".into(), 400),
        ("events?limit=-1".into(), 400),
        ("events?offset=60000".into(), 400),
        ("events?person_id=x".into(), 400),
        ("events?properties=x".into(), 400),
        ("events?orderBy=x".into(), 400),
        ("events?before=yesterday".into(), 400),
    ] {
        let (status, body) = api.call("GET", &path, Value::Null).await;
        assert_eq!(status, expected, "{path}: {body}");
    }
    api.denied("GET", "events", Value::Null).await;
    api.denied("GET", &format!("events/{}", uuid(1)), Value::Null)
        .await;
}
