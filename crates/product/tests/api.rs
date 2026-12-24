//! The endpoints, against the lane's database.
#![allow(clippy::unwrap_used)]

use std::ops::Range;
use std::sync::Arc;

use app_core::blob::{BlobError, BlobStore};
use app_core::client::ClientAddress;
use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing::{self, FakeQueries};
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use bytes::Bytes;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct Api {
    context: Context,
    router: Router,
    queries: FakeQueries,
    team: Team,
    foreign: Team,
}

impl Api {
    async fn start() -> Self {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await;
        Self::with(&context, team).await
    }

    async fn with(context: &Context, team: Team) -> Self {
        let foreign = testing::new_team(context).await;
        let mut context = testing::context_with(vec![team.clone(), foreign.clone()]);
        let queries = FakeQueries {
            results: json!([{"count": 7}]),
            ..Default::default()
        };
        context.query = Arc::new(queries.clone());
        let router = app_product::routes().split_for_parts().0;
        Self {
            router: router.with_state(context.clone()),
            context,
            queries,
            team,
            foreign,
        }
    }

    async fn send(
        &self,
        auth: Option<&str>,
        method: &str,
        path: &str,
        body: Value,
    ) -> (u16, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let request = request
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    async fn call(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        let path = format!("/api/projects/{}/{rest}", self.team.id);
        self.send(Some(&format!("Test {}", self.team.id)), method, &path, body)
            .await
    }

    #[track_caller]
    fn ok(&self, method: &str, rest: &str, body: Value) -> impl Future<Output = Value> {
        let place = std::panic::Location::caller();
        async move {
            let (status, answer) = self.call(method, rest, body).await;
            assert!(
                (200..300).contains(&status),
                "{place} {method} {rest}: {status} {answer}"
            );
            answer
        }
    }

    async fn insight(&self, name: &str) -> Value {
        self.ok(
            "POST",
            "insights/",
            json!({"name": name, "query": trends()}),
        )
        .await
    }

    fn asked(&self) -> usize {
        self.queries.requests.lock().unwrap().len()
    }
}

fn trends() -> Value {
    json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "series": []}})
}

fn names(list: &Value) -> Vec<&str> {
    let list = list["results"].as_array().unwrap();
    list.iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn insights_are_saved_found_and_changed() {
    let api = Api::start().await;
    let made = api
        .ok(
            "POST",
            "insights/",
            json!({"name": " Sign-ups ", "query": trends(), "tags": ["B", "a", "b"]}),
        )
        .await;
    assert_eq!(
        (&made["name"], &made["tags"]),
        (&json!("Sign-ups"), &json!(["a", "b"]))
    );
    let short = made["short_id"].as_str().unwrap().to_owned();
    assert_eq!(short.len(), 8);
    assert_eq!(made["created_by"]["id"], 1);
    let sql = json!({"kind": "HogQLQuery", "query": "select 1"});
    let other = api
        .ok("POST", "insights/", json!({"name": "100%", "query": sql}))
        .await;

    // By either id, with and without the slash, and below the path of environments.
    let by_number = api
        .ok("GET", &format!("insights/{}/", made["id"]), Value::Null)
        .await;
    assert_eq!(by_number["short_id"], json!(short));
    let path = format!("/api/environments/{}/insights/{short}", api.team.id);
    let auth = format!("Test {}", api.team.id);
    assert_eq!(
        api.send(Some(&auth), "GET", &path, Value::Null).await.0,
        200
    );

    for (query, expected) in [
        ("", vec!["100%", "Sign-ups"]),
        ("?search=sign", vec!["Sign-ups"]),
        ("?search=%25", vec!["100%"]),
        ("?search=B", vec!["Sign-ups"]),
        ("?insight=TRENDS", vec!["Sign-ups"]),
        ("?insight=SQL", vec!["100%"]),
        ("?tags=[%22a%22]", vec!["Sign-ups"]),
        ("?created_by=2", vec![]),
        ("?user=true&date_from=-1d", vec!["100%", "Sign-ups"]),
        ("?favorited=true", vec![]),
        ("?order=-name&limit=1", vec!["Sign-ups"]),
        ("?dashboards=[1]", vec![]),
    ] {
        let list = api
            .ok("GET", &format!("insights/{query}"), Value::Null)
            .await;
        assert_eq!(names(&list), expected, "{query}");
    }
    let page = api
        .ok("GET", "insights/?limit=1&search=s", Value::Null)
        .await;
    assert_eq!((&page["count"], &page["next"]), (&json!(1), &Value::Null));

    let path = format!("insights/{short}/");
    let changed = api
        .ok("PATCH", &path, json!({"name": "New", "favorited": true}))
        .await;
    assert_eq!(
        (&changed["name"], &changed["favorited"]),
        (&json!("New"), &json!(true))
    );
    assert_eq!(changed["query"], trends(), "the rest stays");

    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(api.call("GET", &path, Value::Null).await.0, 404);
    assert_eq!(api.call("PATCH", &path, json!({"name": "x"})).await.0, 404);
    let back = api.ok("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(back["name"], "New");
    let history = api
        .ok("GET", &format!("{path}activity/"), Value::Null)
        .await;
    let actions: Vec<_> = history["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["activity"].clone())
        .collect();
    assert_eq!(actions, ["restored", "deleted", "updated", "created"]);
    let renamed = &history["results"][2]["detail"]["changes"];
    assert_eq!(
        renamed[0],
        json!({"field": "name", "before": "Sign-ups", "after": "New"})
    );

    api.ok(
        "POST",
        "insights/viewed/",
        json!({"insight_ids": [other["id"]]}),
    )
    .await;
    let seen = api.ok("GET", "insights/my_last_viewed/", Value::Null).await;
    assert_eq!(
        (seen.as_array().unwrap().len(), &seen[0]["name"]),
        (1, &json!("100%"))
    );
}

#[tokio::test]
async fn insights_of_alerts_on_logs_can_be_left_out() {
    let api = Api::start().await;
    let mine = api.insight("Mine").await;
    let body =
        json!({"name": "Errors", "description": "Made for an alert on logs.", "query": trends()});
    api.ok("POST", "insights/", body).await;
    // Someone wrote another description. The alert still says what it is for.
    let body = json!({"name": "Warnings", "description": "Too many?", "query": trends()});
    let other = api.ok("POST", "insights/", body).await;
    for (insight, config) in [
        (
            &other["id"],
            json!({"type": "HogQLAlertConfig", "logs": {"filter": {}, "trigger": {}}}),
        ),
        // An alert of another kind does not hide its insight.
        (
            &mine["id"],
            json!({"type": "TrendsAlertConfig", "series_index": 0}),
        ),
    ] {
        sqlx::query(
            "INSERT INTO alerts (team_id, insight_id, name, config) VALUES ($1, $2, 'One', $3)",
        )
        .bind(api.team.id)
        .bind(insight.as_i64())
        .bind(config)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    }
    let all = api.ok("GET", "insights/", Value::Null).await;
    assert_eq!(all["count"], 3);
    let own = api
        .ok("GET", "insights/?hide_log_alerts=true", Value::Null)
        .await;
    assert_eq!(own["count"], 1);
    assert_eq!(own["results"][0]["name"], "Mine");
}

#[tokio::test]
async fn bad_input_and_strangers() {
    let api = Api::start().await;
    let insight = api.insight("Mine").await;
    let dashboard = api.ok("POST", "dashboards/", json!({"name": "Mine"})).await;
    let theirs = api
        .send(
            Some(&format!("Test {}", api.foreign.id)),
            "POST",
            &format!("/api/projects/{}/dashboards/", api.foreign.id),
            json!({"name": "Theirs"}),
        )
        .await;
    assert_eq!(theirs.0, 201);
    let theirs = &theirs.1["id"];
    for (method, path, body, attr) in [
        ("POST", "insights/", json!({}), "query"),
        ("POST", "insights/", json!({"query": {"x": 1}}), "query"),
        (
            "POST",
            "insights/",
            json!({"filters": {"insight": "TRENDS", "events": "what"}}),
            "filters",
        ),
        (
            "POST",
            "insights/",
            json!({"query": trends(), "name": 5}),
            "name",
        ),
        (
            "POST",
            "insights/",
            json!({"query": trends(), "tags": "a"}),
            "tags",
        ),
        (
            "POST",
            "insights/",
            json!({"query": trends(), "dashboards": [theirs]}),
            "dashboards",
        ),
        ("GET", "insights/?order=password", Value::Null, "order"),
        ("GET", "insights/?date_from=soon", Value::Null, "date_from"),
        ("POST", "dashboards/", json!({"filters": []}), "filters"),
        (
            "POST",
            "dashboards/",
            json!({"use_template": "no"}),
            "use_template",
        ),
        (
            "POST",
            "insight_variables/",
            json!({"name": "a", "type": "Colour"}),
            "type",
        ),
        (
            "PATCH",
            "home/",
            json!({"primary_dashboard": theirs}),
            "primary_dashboard",
        ),
    ] {
        let (status, answer) = api.call(method, path, body.clone()).await;
        assert_eq!(
            (status, &answer["attr"]),
            (400, &json!(attr)),
            "{method} {path} {body}: {answer}"
        );
    }

    // Old programs send filters.
    let old = json!({"name": "Old", "filters": {"insight": "FUNNELS", "events": [{"id": "a"}]}});
    let made = api.ok("POST", "insights/", old).await;
    assert_eq!(made["query"]["source"]["kind"], "FunnelsQuery");

    let team = api.team.id;
    let stranger = format!("Test {}", api.foreign.id);
    let reader = format!("Test {team} readonly");
    let short = insight["short_id"].as_str().unwrap();
    let id = &dashboard["id"];
    for path in [
        "insights/".to_owned(),
        format!("insights/{short}/"),
        format!("insights/{short}/sharing/"),
        "dashboards/".into(),
        format!("dashboards/{id}/"),
        format!("dashboards/{id}/sharing/"),
        "dashboard_templates/".into(),
        "insight_variables/".into(),
        "search/?q=a".into(),
        "home/".into(),
    ] {
        let path = format!("/api/projects/{team}/{path}");
        assert_eq!(
            api.send(None, "GET", &path, Value::Null).await.0,
            401,
            "{path}"
        );
        assert_eq!(
            api.send(Some(&stranger), "GET", &path, Value::Null).await.0,
            404,
            "{path}"
        );
        assert_eq!(
            api.send(Some(&reader), "GET", &path, Value::Null).await.0,
            200,
            "{path}"
        );
    }
    for (method, path) in [
        ("POST", "insights/".to_owned()),
        ("PATCH", format!("insights/{short}/")),
        ("DELETE", format!("dashboards/{id}/")),
        ("PATCH", format!("dashboards/{id}/sharing/")),
    ] {
        let path = format!("/api/projects/{team}/{path}");
        assert_eq!(
            api.send(Some(&reader), method, &path, json!({})).await.0,
            403,
            "{path}"
        );
    }
    // Through the other project, whose member may write.
    for path in [format!("insights/{short}/"), format!("dashboards/{id}/")] {
        let path = format!("/api/projects/{}/{path}", api.foreign.id);
        assert_eq!(
            api.send(Some(&stranger), "PATCH", &path, json!({"name": "x"}))
                .await
                .0,
            404
        );
    }
    let body = json!({"tiles": [{"insight": insight["id"]}]});
    let path = format!("/api/projects/{}/dashboards/", api.foreign.id);
    let (status, _) = api.send(Some(&stranger), "POST", &path, body).await;
    assert_eq!(status, 400, "an insight of another project");
}

#[tokio::test]
async fn results_are_kept() {
    let api = Api::start().await;
    let insight = api.insight("A").await;
    let path = format!("insights/{}/", insight["short_id"].as_str().unwrap());
    let first = api.ok("GET", &path, Value::Null).await;
    assert_eq!((&first["result"], api.asked()), (&Value::Null, 0));
    let fresh = api
        .ok("GET", &format!("{path}?refresh=blocking"), Value::Null)
        .await;
    assert_eq!((&fresh["result"], api.asked()), (&json!([{"count": 7}]), 1));
    let kept = api.ok("GET", &path, Value::Null).await;
    assert_eq!(
        (&kept["result"], &kept["is_cached"], api.asked()),
        (&fresh["result"], &json!(true), 1)
    );
    // Other filters are another question.
    let filtered = format!("{path}?filters_override=%7B%22date_from%22:%22-1d%22%7D");
    assert_eq!(
        api.ok("GET", &filtered, Value::Null).await["result"],
        Value::Null
    );
}

#[tokio::test]
async fn dashboards_and_tiles() {
    let api = Api::start().await;
    let (a, b) = (api.insight("A").await, api.insight("B").await);
    let made = api
        .ok("POST", "dashboards/", json!({"name": "Main", "pinned": true, "filters": {"date_from": "-7d"},
            "tiles": [{"insight": a["id"], "layouts": {"sm": {"x": 0, "y": 5, "w": 6, "h": 5}}},
                {"text": {"body": "# Hello"}, "layouts": {"sm": {"x": 0, "y": 0, "w": 12, "h": 2}}}]}))
        .await;
    let id = made["id"].as_i64().unwrap();
    let path = format!("dashboards/{id}/");
    assert_eq!(
        made["tiles"][0]["text"]["body"], "# Hello",
        "in the order of their places"
    );
    let tile = made["tiles"][1]["id"].clone();

    // From the side of the insight.
    let placed = api
        .ok(
            "PATCH",
            &format!("insights/{}/", b["id"]),
            json!({"dashboards": [id]}),
        )
        .await;
    assert_eq!(placed["dashboards"], json!([id]));
    let on = api
        .ok("GET", &format!("insights/?dashboards=[{id}]"), Value::Null)
        .await;
    assert_eq!(on["count"], 2);

    // The filters of the tile win over those of the dashboard.
    let change = json!({"tiles": [{"id": tile, "color": "blue", "filters_overrides": {"date_from": "-1d"}}]});
    let changed = api.ok("PATCH", &path, change).await;
    assert_eq!(changed["tiles"][1]["color"], "blue");
    assert_eq!(changed["tiles"][1]["layouts"]["sm"]["y"], 5, "stays");
    let full = api
        .ok("GET", &format!("{path}?refresh=blocking"), Value::Null)
        .await;
    assert_eq!(full["tiles"][1]["insight"]["result"], json!([{"count": 7}]));
    let mut dates: Vec<_> = api
        .queries
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(_, request)| {
            request.filters_override.clone().unwrap()["date_from"]
                .clone()
                .to_string()
        })
        .collect();
    dates.sort();
    assert_eq!(dates, ["\"-1d\"", "\"-7d\""]);

    // Copies: with the same insights, or with their own.
    let copy = api
        .ok("POST", "dashboards/", json!({"use_dashboard": id}))
        .await;
    assert_eq!(
        (&copy["name"], copy["tiles"].as_array().unwrap().len()),
        (&json!("Main (copy)"), 3)
    );
    assert_eq!(copy["tiles"][1]["insight"]["id"], a["id"]);
    let deep = json!({"use_dashboard": id, "duplicate_tiles": true, "name": "Own"});
    let deep = api.ok("POST", "dashboards/", deep).await;
    assert_ne!(deep["tiles"][1]["insight"]["id"], a["id"]);
    assert_eq!(deep["tiles"][1]["insight"]["name"], "A");

    let empty = api.ok("POST", "dashboards/", json!({})).await;
    let body = json!({"to_dashboard": empty["id"], "tile": {"id": tile}});
    let left = api.ok("PATCH", &format!("{path}move_tile/"), body).await;
    assert_eq!(left["tiles"].as_array().unwrap().len(), 2);
    let moved = api
        .ok(
            "GET",
            &format!("dashboards/{}/?basic=true", empty["id"]),
            Value::Null,
        )
        .await;
    assert_eq!(moved["tiles"][0]["insight"]["name"], "A");
    let body = json!({"from_dashboard_id": empty["id"], "tile_id": moved["tiles"][0]["id"]});
    let back = api.ok("POST", &format!("{path}copy_tile/"), body).await;
    assert_eq!(back["tiles"].as_array().unwrap().len(), 3);

    let text = &back["tiles"][0]["id"];
    let gone = api
        .ok(
            "PATCH",
            &path,
            json!({"tiles": [{"id": text, "deleted": true}]}),
        )
        .await;
    assert_eq!(gone["tiles"].as_array().unwrap().len(), 2);

    // Deleting takes only insights along that are nowhere else.
    api.ok(
        "PATCH",
        &format!("dashboards/{}/", deep["id"]),
        json!({"deleted": true, "delete_insights": true}),
    )
    .await;
    assert_eq!(
        api.call("GET", &format!("dashboards/{}/", deep["id"]), Value::Null)
            .await
            .0,
        404
    );
    let copied = format!("insights/{}/", deep["tiles"][1]["insight"]["id"]);
    assert_eq!(api.call("GET", &copied, Value::Null).await.0, 404);
    api.ok("DELETE", &path, Value::Null).await;
    api.ok("GET", &format!("insights/{}/", a["id"]), Value::Null)
        .await;
    let restored = api.ok("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(restored["tiles"].as_array().unwrap().len(), 2);
    let list = api.ok("GET", "dashboards/?search=main", Value::Null).await;
    assert_eq!(names(&list), ["Main", "Main (copy)"], "pinned first");
}

#[tokio::test]
async fn tiles_are_duplicated_and_come_back() {
    let api = Api::start().await;
    let a = api.insight("A").await;
    let over = json!({"date_from": "-1d", "import_loss": [{"path": "x"}]});
    let made = api
        .ok(
            "POST",
            "dashboards/",
            json!({"name": "Main", "tiles": [
            {"insight": a["id"], "color": "blue", "filters_overrides": over,
                "layouts": {"sm": {"x": 6, "y": 0, "w": 6, "h": 3}}},
            {"text": {"body": "Below"}, "layouts": {"sm": {"x": 0, "y": 3, "w": 12, "h": 1}}}]}),
        )
        .await;
    let path = format!("dashboards/{}/", made["id"]);
    let tile = made["tiles"][0].clone();
    assert_eq!(
        tile["filters_overrides"], over,
        "as it was before it was removed"
    );
    let twice = api
        .ok(
            "POST",
            &format!("{path}duplicate_tile/"),
            json!({"tile_id": tile["id"]}),
        )
        .await;
    let tiles = twice["tiles"].as_array().unwrap();
    assert_eq!(tiles.len(), 3);
    assert_eq!(tiles[1]["insight"]["name"], "A (copy)");
    assert_ne!(tiles[1]["insight"]["id"], a["id"]);
    assert_eq!(tiles[1]["color"], "blue");
    assert_eq!(
        tiles[1]["layouts"]["sm"],
        json!({"x": 6, "y": 3, "w": 6, "h": 3})
    );
    assert_eq!(tiles[2]["layouts"]["sm"]["y"], 6, "makes room");
    let body = json!({"tile_id": tiles[2]["id"]});
    let texts = api
        .ok("POST", &format!("{path}duplicate_tile/"), body)
        .await;
    assert_eq!(texts["tiles"][3]["text"]["body"], "Below");
    for wrong in [json!({"tile_id": 1}), json!({})] {
        let (status, _) = api
            .call("POST", &format!("{path}duplicate_tile/"), wrong)
            .await;
        assert!([400, 404].contains(&status));
    }

    // The list says when the caller has seen it.
    let seen = |list: Value| list["results"][0]["last_viewed_at"].clone();
    assert_eq!(
        seen(api.ok("GET", "dashboards/", Value::Null).await),
        Value::Null
    );
    api.ok("GET", &format!("{path}?basic=true"), Value::Null)
        .await;
    assert!(seen(api.ok("GET", "dashboards/", Value::Null).await).is_string());

    // Nobody gets anything into a project that is not theirs.
    let body = json!({"to_project": api.foreign.id});
    let (status, _) = api
        .call("POST", &format!("{path}copy_to_project/"), body)
        .await;
    assert!([403, 404].contains(&status), "{status}");
    let body = json!({"to_project": api.team.id});
    let copy = api
        .ok("POST", &format!("{path}copy_to_project/"), body)
        .await;
    assert_eq!(
        (&copy["name"], copy["tiles"].as_array().unwrap().len()),
        (&json!("Main"), 4)
    );
    assert_ne!(copy["tiles"][0]["insight"]["id"], a["id"]);
    assert_eq!(copy["tiles"][0]["color"], "blue");
}

#[tokio::test]
async fn templates_are_changed_and_copied() {
    let api = Api::start().await;
    let body = json!({"template_name": "Ours", "tiles": [{"type": "TEXT", "body": "Hi"}]});
    let made = api.ok("POST", "dashboard_templates/", body).await;
    assert_eq!(
        (&made["scope"], &made["is_own"]),
        (&json!("team"), &json!(true))
    );
    let path = format!("dashboard_templates/{}/", made["id"].as_str().unwrap());
    let change = json!({"template_name": " Theirs ", "tags": ["B"], "scope": "organization"});
    let changed = api.ok("PATCH", &path, change).await;
    assert_eq!(
        (
            &changed["template_name"],
            &changed["tags"],
            &changed["scope"]
        ),
        (&json!("Theirs"), &json!(["b"]), &json!("organization"))
    );
    assert_eq!(changed["tiles"], made["tiles"], "the rest stays");
    for wrong in [
        json!({"template_name": " "}),
        json!({"scope": "global"}),
        json!({"variables": {}}),
    ] {
        assert_eq!(api.call("PATCH", &path, wrong).await.0, 400);
    }
    let copy = json!({"to_project": api.team.id});
    let copy = api.ok("POST", &format!("{path}copy/"), copy).await;
    assert_ne!(copy["id"], made["id"]);
    assert_eq!(
        (&copy["template_name"], &copy["scope"]),
        (&json!("Theirs"), &json!("team"))
    );
    let nowhere = "dashboard_templates/00000000-0000-0000-0000-000000000000/";
    assert_eq!(api.call("PATCH", nowhere, json!({"tags": []})).await.0, 404);
}

#[tokio::test]
async fn templates_are_shared_inside_of_an_organization() {
    let api = Api::start().await;
    let postgres = &api.context.postgres;
    let organization = testing::own_organization(&api.context, &api.team).await;
    let body = json!({"template_name": "Shared", "scope": "organization"});
    let made = api.ok("POST", "dashboard_templates/", body).await;
    let hidden = json!({"template_name": "Hidden"});
    api.ok("POST", "dashboard_templates/", hidden).await;

    let auth = format!("Test {}", api.foreign.id);
    let base = format!("/api/projects/{}/dashboard_templates/", api.foreign.id);
    // Those that others share in the organisation of all tests can be there too.
    let seen = async || {
        let (status, list) = api.send(Some(&auth), "GET", &base, Value::Null).await;
        assert_eq!(status, 200, "{list}");
        let list = list["results"].as_array().unwrap().clone();
        assert!(list.iter().all(|one| one["template_name"] != "Hidden"));
        list.into_iter().find(|one| one["id"] == made["id"])
    };
    assert_eq!(seen().await, None, "another organisation");
    sqlx::query("UPDATE projects SET organization_id = $2 WHERE id = $1")
        .bind(api.foreign.project_id)
        .bind(organization)
        .execute(postgres)
        .await
        .unwrap();
    assert_eq!(seen().await.unwrap()["is_own"], false);
    let path = format!("{base}{}/", made["id"].as_str().unwrap());
    let change = json!({"template_name": "Mine now"});
    assert_eq!(api.send(Some(&auth), "PATCH", &path, change).await.0, 404);
    assert_eq!(
        api.send(Some(&auth), "DELETE", &path, Value::Null).await.0,
        404
    );
    sqlx::query("UPDATE projects SET deletion_requested_at = now() WHERE id = $1")
        .bind(api.team.project_id)
        .execute(postgres)
        .await
        .unwrap();
    assert_eq!(seen().await, None, "its project was deleted");
}

#[tokio::test]
async fn pictures_are_kept_and_shown() {
    let api = Api::start().await;
    let made = api
        .ok(
            "POST",
            "uploaded_media/",
            json!({"name": "dot.gif", "data": DOT}),
        )
        .await;
    let path = made["image_location"].as_str().unwrap().to_owned();
    let request = Request::builder().uri(&path).body(Body::empty()).unwrap();
    let response = api.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "image/gif");
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    let policy = &response.headers()["content-security-policy"];
    assert_eq!(policy, "default-src 'none'; sandbox");
    // An SVG could have scripts.
    for wrong in ["PHN2Zz48L3N2Zz4=", "not base64", ""] {
        let (status, _) = api
            .call("POST", "uploaded_media/", json!({"data": wrong}))
            .await;
        assert_eq!(status, 400, "{wrong}");
    }
    for unknown in ["x", "00000000-0000-0000-0000-000000000000"] {
        let (status, _) = api
            .send(
                None,
                "GET",
                &format!("/uploaded_media/{unknown}"),
                Value::Null,
            )
            .await;
        assert_eq!(status, 404);
    }
}

const DOT: &str = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

#[tokio::test]
async fn only_those_who_may_write_upload_pictures() {
    let api = Api::start().await;
    let path = format!("/api/projects/{}/uploaded_media/", api.team.id);
    let own = format!("Test {}", api.team.id);
    let readonly = format!("{own} readonly");
    let stranger = format!("Test {}", api.foreign.id);
    let callers = [
        (None, 401),
        (Some(&stranger), 404),
        (Some(&readonly), 403),
        (Some(&own), 201),
    ];
    for (caller, expected) in callers {
        // The name says nothing about what it is.
        let body = json!({"name": "x.html", "data": DOT});
        let caller = caller.map(String::as_str);
        let (status, answer) = api.send(caller, "POST", &path, body).await;
        assert_eq!(status, expected, "{caller:?} {answer}");
        if status == 201 {
            assert_eq!(answer["content_type"], "image/gif");
        }
    }
    let html = json!({"name": "x.png", "data": "PCFkb2N0eXBlIGh0bWw+"});
    assert_eq!(api.call("POST", "uploaded_media/", html).await.0, 400);
}

async fn pictures(api: &Api) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM uploaded_media WHERE team_id = $1")
        .bind(api.team.id)
        .fetch_one(&api.context.postgres)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_project_has_a_limit_for_pictures() {
    let api = Api::start().await;
    sqlx::query(
        "INSERT INTO uploaded_media (team_id, file_name, content_type, location)
         SELECT $1, '', 'image/gif', 'media/none' FROM generate_series(1, 999)",
    )
    .bind(api.team.id)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let dot = json!({"data": DOT});
    api.ok("POST", "uploaded_media/", dot.clone()).await;
    let (status, answer) = api.call("POST", "uploaded_media/", dot).await;
    assert_eq!((status, &answer["attr"]), (400, &json!("data")));
    assert_eq!(pictures(&api).await, 1000);
    let prefix = format!("media/{}/", api.team.id);
    let files = api.context.blobs.list(&prefix, "", 10).await.unwrap();
    assert_eq!(files.len(), 1, "nothing is stored for the one too many");
}

/// A store whose disk is full.
struct FullDisk;

#[async_trait::async_trait]
impl BlobStore for FullDisk {
    async fn put(&self, _: &str, _: Bytes) -> Result<(), BlobError> {
        Err(BlobError::Storage("no space".into()))
    }

    async fn get(&self, _: &str, _: Range<u64>) -> Result<Bytes, BlobError> {
        Err(BlobError::NotFound)
    }

    async fn size(&self, _: &str) -> Result<u64, BlobError> {
        Err(BlobError::NotFound)
    }

    async fn delete(&self, _: &str) -> Result<(), BlobError> {
        Ok(())
    }

    async fn list(&self, _: &str, _: &str, _: usize) -> Result<Vec<String>, BlobError> {
        Ok(Vec::new())
    }
}

#[tokio::test]
async fn a_picture_that_cannot_be_stored_leaves_nothing() {
    let mut api = Api::start().await;
    api.context.blobs = Arc::new(FullDisk);
    let router = app_product::routes().split_for_parts().0;
    api.router = router.with_state(api.context.clone());
    let dot = json!({"data": DOT});
    assert_eq!(api.call("POST", "uploaded_media/", dot).await.0, 503);
    assert_eq!(pictures(&api).await, 0);
}

#[tokio::test]
async fn templates_and_variables() {
    let api = Api::start().await;
    let own = json!({"template_name": "Ours", "variables": [{"id": "E", "default": {"kind": "EventsNode", "event": "x"}}],
        "tiles": [{"type": "INSIGHT", "name": "T", "query": {"kind": "TrendsQuery", "series": ["{E}"]}},
            {"type": "TEXT", "body": "Hi"}]});
    let kept = api.ok("POST", "dashboard_templates/", own).await;
    let list = api.ok("GET", "dashboard_templates/", Value::Null).await;
    for template in list["results"].as_array().unwrap() {
        let made = api
            .ok(
                "POST",
                "dashboards/",
                json!({"use_template": template["template_name"]}),
            )
            .await;
        let tiles = made["tiles"].as_array().unwrap();
        assert_eq!(tiles.len(), template["tiles"].as_array().unwrap().len());
        assert!(
            !made.to_string().contains("\"{"),
            "every place is filled: {made}"
        );
    }
    let chosen = json!({"template": kept, "name": "Mine", "template_variables": {"E": {"kind": "ActionsNode", "id": 3}}});
    let made = api
        .ok("POST", "dashboards/create_from_template_json/", chosen)
        .await;
    assert_eq!(made["tiles"][0]["insight"]["query"]["series"][0]["id"], 3);
    api.ok(
        "DELETE",
        &format!("dashboard_templates/{}/", kept["id"].as_str().unwrap()),
        Value::Null,
    )
    .await;

    let variable = api
        .ok(
            "POST",
            "insight_variables/",
            json!({"name": "My Land!", "type": "List", "values": ["DE"], "default_value": "DE"}),
        )
        .await;
    assert_eq!(variable["code_name"], "my_land");
    let twice = api
        .call(
            "POST",
            "insight_variables/",
            json!({"name": "my land", "type": "String"}),
        )
        .await;
    assert_eq!(twice.0, 400);
    let path = format!("insight_variables/{}/", variable["id"].as_str().unwrap());
    let changed = api
        .ok(
            "PATCH",
            &path,
            json!({"name": "Land", "default_value": null}),
        )
        .await;
    assert_eq!(
        (&changed["code_name"], &changed["default_value"]),
        (&json!("my_land"), &Value::Null)
    );
    assert_eq!(
        (&changed["is_multi"], &changed["values_query"]),
        (&json!(false), &Value::Null)
    );
    let more = json!({"is_multi": true, "values_query": " SELECT DISTINCT event FROM events "});
    let changed = api.ok("PATCH", &path, more).await;
    assert_eq!(
        (&changed["is_multi"], &changed["values_query"]),
        (&json!(true), &json!("SELECT DISTINCT event FROM events"))
    );
    let changed = api.ok("PATCH", &path, json!({"values_query": null})).await;
    assert_eq!(
        (&changed["is_multi"], &changed["values_query"]),
        (&json!(true), &Value::Null)
    );
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(
        api.ok("GET", "insight_variables/", Value::Null).await["count"],
        0
    );
}

#[tokio::test]
async fn versions_of_sql() {
    let api = Api::start().await;
    let sql = |text: &str| {
        json!({"kind": "DataVisualizationNode", "display": "ActionsTable",
            "source": {"kind": "HogQLQuery", "query": text}})
    };
    let made = json!({"name": "A", "query": sql("select 1")});
    let made = api.ok("POST", "insights/", made).await;
    let path = format!("insights/{}/", made["short_id"].as_str().unwrap());
    let versions = format!("{path}versions/");
    // Another name or chart is no version.
    let mut bars = sql("select 1");
    bars["display"] = json!("ActionsBar");
    api.ok("PATCH", &path, json!({"name": "B"})).await;
    api.ok("PATCH", &path, json!({"query": bars})).await;
    api.ok("PATCH", &path, json!({"query": sql("select 2")}))
        .await;
    let texts = |page: &Value| -> Vec<String> {
        let list = page["results"].as_array().unwrap();
        let texts = list.iter().map(|one| one["sql"].as_str().unwrap());
        texts.map(str::to_owned).collect()
    };
    let page = api.ok("GET", &versions, Value::Null).await;
    assert_eq!(texts(&page), ["select 2", "select 1"]);
    assert_eq!(page["results"][0]["user"]["id"], 1);

    // One from before versions were kept: its next change keeps both.
    sqlx::query("DELETE FROM insight_versions WHERE insight_id = $1")
        .bind(made["id"].as_i64().unwrap())
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let page = api.ok("GET", &versions, Value::Null).await;
    assert_eq!(page["count"], 0);
    api.ok("PATCH", &path, json!({"query": sql("select 3")}))
        .await;
    let page = api.ok("GET", &versions, Value::Null).await;
    assert_eq!(texts(&page), ["select 3", "select 2"]);

    let trends = api.insight("Trends").await;
    let path = format!(
        "insights/{}/versions/",
        trends["short_id"].as_str().unwrap()
    );
    assert_eq!(api.ok("GET", &path, Value::Null).await["count"], 0);
    let stranger = format!("Test {}", api.foreign.id);
    let theirs = format!("/api/projects/{}/{versions}", api.foreign.id);
    let answer = api.send(Some(&stranger), "GET", &theirs, Value::Null).await;
    assert_eq!(answer.0, 404);
}

#[tokio::test]
async fn insights_of_a_variable() {
    let api = Api::start().await;
    let variable = json!({"name": "Land", "type": "String"});
    let variable = api.ok("POST", "insight_variables/", variable).await;
    let id = variable["id"].as_str().unwrap();
    let source = json!({"kind": "HogQLQuery", "query": "select {variables.land}",
        "variables": {id: {"variableId": id, "code_name": "land", "value": "DE"}}});
    let wrapped = json!({"kind": "DataVisualizationNode", "source": source});
    api.ok("POST", "insights/", json!({"name": "B", "query": wrapped}))
        .await;
    api.ok("POST", "insights/", json!({"name": "A", "query": source}))
        .await;
    api.insight("Without").await;
    let path = format!("insight_variables/{id}/insights/");
    let page = api.ok("GET", &path, Value::Null).await;
    assert_eq!(names(&page), ["A", "B"]);
    let stranger = format!("Test {}", api.foreign.id);
    let theirs = format!("/api/projects/{}/{path}", api.foreign.id);
    let answer = api.send(Some(&stranger), "GET", &theirs, Value::Null).await;
    assert_eq!(answer.0, 404);
}

#[tokio::test]
async fn buttons_widgets_and_groups() {
    let api = Api::start().await;
    let button = json!({"url": "/insights/new", "text": " New ", "style": "secondary"});
    let widget = json!({"widget_type": "session_replay_list", "name": "Replays",
        "config": {"secret_filter": "customer-7"}});
    let made = json!({"name": "Board", "group_display": "tabs",
        "groups": {"sales": {"title": "Sales", "color": "green"}},
        "tiles": [{"button_tile": button, "group_key": "sales"}, {"widget": widget}]});
    let board = api.ok("POST", "dashboards/", made).await;
    let path = format!("dashboards/{}/", board["id"]);
    let tile = |board: &Value, key: &str| {
        let tiles = board["tiles"].as_array().unwrap();
        tiles
            .iter()
            .find(|tile| tile[key].is_object())
            .unwrap()
            .clone()
    };
    let old = tile(&board, "button_tile");
    assert_eq!(old["button_tile"]["text"], "New");
    assert_eq!(old["button_tile"]["placement"], "left");
    assert_eq!(old["group_key"], "sales");
    assert_eq!(
        board["customization"]["groups"]["sales"]["collapsed"],
        false
    );

    // Changes keep what is not in them.
    let shown = tile(&board, "widget");
    let change = json!({"group_display": "sections", "tiles": [
        {"id": old["id"], "button_tile": {"url": "https://example.com", "text": "Go"}},
        {"id": shown["id"], "widget": {"name": "Videos"}, "group_key": "sales"}]});
    let board = api.ok("PATCH", &path, change).await;
    assert_eq!(board["customization"]["group_display"], "sections");
    assert_eq!(board["customization"]["groups"]["sales"]["title"], "Sales");
    let (button, widget) = (tile(&board, "button_tile"), tile(&board, "widget"));
    assert_eq!(button["button_tile"]["url"], "https://example.com");
    assert_eq!(button["group_key"], "sales");
    assert_eq!(widget["widget"]["name"], "Videos");
    assert_eq!(widget["widget"]["config"]["secret_filter"], "customer-7");
    assert_eq!(widget["group_key"], "sales");

    for bad in [
        json!({"tiles": [{"button_tile": {"url": "javascript:alert(1)", "text": "x"}}]}),
        json!({"tiles": [{"button_tile": {"url": "//example.com", "text": "x"}}]}),
        json!({"tiles": [{"button_tile": {"url": "/x", "text": " "}}]}),
        json!({"tiles": [{"widget": {"widget_type": "<b>"}}]}),
        json!({"tiles": [{"widget": {"name": "x"}}]}),
        json!({"tiles": [{"text": {"body": "x"}, "button_tile": {"url": "/x", "text": "x"}}]}),
        json!({"tiles": [{"id": button["id"], "group_key": 5}]}),
        json!({"groups": {"a": {"color": "pink"}}}),
        json!({"group_display": "list"}),
    ] {
        assert_eq!(api.call("PATCH", &path, bad.clone()).await.0, 400, "{bad}");
    }

    // A copy has all of it, a tile on another dashboard has no group.
    let copy = json!({"use_dashboard": board["id"]});
    let copy = api.ok("POST", "dashboards/", copy).await;
    assert_eq!(copy["customization"], board["customization"]);
    assert_eq!(tile(&copy, "widget")["group_key"], "sales");
    let other = api
        .ok("POST", "dashboards/", json!({"name": "Other"}))
        .await;
    let moved = json!({"tile": {"id": button["id"]}, "to_dashboard": other["id"]});
    let left = api.ok("PATCH", &format!("{path}move_tile/"), moved).await;
    assert_eq!(left["tiles"].as_array().unwrap().len(), 1);
    let other = api
        .ok("GET", &format!("dashboards/{}/", other["id"]), Value::Null)
        .await;
    assert_eq!(tile(&other, "button_tile")["group_key"], Value::Null);

    // Through a template.
    let template = json!({"template_name": "Kept", "customization": board["customization"],
        "tiles": [{"type": "BUTTON", "button_tile": button["button_tile"], "group_key": "sales"},
            {"type": "WIDGET", "widget": widget["widget"]}, {"type": "TEXT", "body": "x"}]});
    api.ok("POST", "dashboard_templates/", template).await;
    let from = json!({"use_template": "Kept"});
    let from = api.ok("POST", "dashboards/", from).await;
    assert_eq!(from["tiles"].as_array().unwrap().len(), 3);
    assert_eq!(tile(&from, "button_tile")["group_key"], "sales");
    assert_eq!(from["customization"], board["customization"]);

    // A link shows them, but not the settings of a widget.
    let on = api
        .ok(
            "PATCH",
            &format!("{path}sharing/"),
            json!({"enabled": true}),
        )
        .await;
    let link = format!("/api/shared/{}/", on["access_token"].as_str().unwrap());
    let shown = api.send(None, "GET", &link, Value::Null).await.1;
    let widget = &shown["dashboard"]["tiles"][0]["widget"];
    assert_eq!(widget["name"], "Videos");
    assert!(!shown.to_string().contains("customer-7"), "{shown}");
}

/// As a migration leaves them: kinds and settings that nothing here knows.
#[tokio::test]
async fn unknown_widgets_keep_their_settings() {
    let api = Api::start().await;
    let board = api
        .ok("POST", "dashboards/", json!({"name": "Moved"}))
        .await;
    let config = json!({"limit": 5, "later": {"deep": [1, null, "ü"]}, "none": null});
    let widget = json!({"widget_type": "made_up_later", "name": "", "description": "Why",
        "config": config});
    sqlx::query("INSERT INTO dashboard_tiles (team_id, dashboard_id, widget) VALUES ($1, $2, $3)")
        .bind(api.team.id)
        .bind(board["id"].as_i64())
        .bind(&widget)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let path = format!("dashboards/{}/", board["id"]);
    let widget_of = |board: &Value| {
        let mut widget = board["tiles"][0]["widget"].clone();
        widget.as_object_mut().unwrap().remove("id");
        widget
    };
    let moved = api.ok("GET", &path, Value::Null).await;
    assert_eq!(widget_of(&moved), widget);
    let id = &moved["tiles"][0]["id"];
    let change = json!({"name": "Mine", "groups": {"a": {"title": "A"}}, "tiles": [{"id": id,
        "color": "red", "group_key": "a", "layouts": {"sm": {"x": 1, "y": 0, "w": 4, "h": 4}}}]});
    let changed = api.ok("PATCH", &path, change).await;
    assert_eq!(widget_of(&changed), widget);
    let renamed = json!({"tiles": [{"id": id, "widget": {"name": "New"}}]});
    let renamed = api.ok("PATCH", &path, renamed).await;
    assert_eq!(widget_of(&renamed)["config"], config);
    let copy = json!({"use_dashboard": board["id"]});
    let copy = api.ok("POST", "dashboards/", copy).await;
    assert_eq!(widget_of(&copy)["config"], config);
    // Through a template, in the form that the web app sends.
    let template = json!({"template_name": "Moved one",
        "tiles": [{"type": "WIDGET", "widget": moved["tiles"][0]["widget"]}]});
    api.ok("POST", "dashboard_templates/", template).await;
    let from = json!({"use_template": "Moved one"});
    let from = api.ok("POST", "dashboards/", from).await;
    assert_eq!(widget_of(&from), widget);
}

#[tokio::test]
async fn several_dashboards_are_deleted() {
    let api = Api::start().await;
    let insight = api.insight("Only here").await;
    let kept = api.insight("On two").await;
    let board = async |name: &str, insights: Vec<&Value>| {
        let tiles: Vec<_> = insights
            .iter()
            .map(|i| json!({"insight": i["id"]}))
            .collect();
        let body = json!({"name": name, "tiles": tiles});
        api.ok("POST", "dashboards/", body).await["id"].clone()
    };
    let first = board("First", vec![&insight, &kept]).await;
    let second = board("Second", vec![]).await;
    let third = board("Third", vec![&kept]).await;
    let ids = json!({"ids": [first, second, first, 999_999_999], "delete_insights": true});
    let done = api.ok("POST", "dashboards/bulk_delete/", ids).await;
    assert_eq!(done["deleted"], json!([first, second]));
    assert_eq!(done["skipped"][0]["id"], 999_999_999);
    let all = api.ok("GET", "dashboards/", Value::Null).await;
    assert_eq!(all["count"], 1);
    assert_eq!(all["results"][0]["id"], third);
    let gone = format!("insights/{}/", insight["id"]);
    assert_eq!(api.call("GET", &gone, Value::Null).await.0, 404);
    let there = format!("insights/{}/", kept["id"]);
    assert_eq!(api.call("GET", &there, Value::Null).await.0, 200);
    // For a day they are in a list of their own, and come back with their insights.
    let recent = api.ok("GET", "dashboards/?deleted=true", Value::Null).await;
    assert_eq!(names(&recent), ["Second", "First"]);
    assert!(recent["results"][0]["deleted_at"].is_string());
    api.ok("DELETE", &there, Value::Null).await;
    let path = format!("dashboards/{first}/");
    let back = api.ok("PATCH", &path, json!({"deleted": false})).await;
    let tiles = back["tiles"].as_array().unwrap();
    // One was deleted by itself, and that has nothing to do with the dashboard.
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0]["insight"]["name"], "Only here");
    assert_eq!(api.call("GET", &gone, Value::Null).await.0, 200);
    assert_eq!(api.call("GET", &there, Value::Null).await.0, 404);
    api.ok("PATCH", &there, json!({"deleted": false})).await;
    // An insight that two had goes with the last of them, and comes back with any.
    let fourth = board("Fourth", vec![&insight]).await;
    let ids = json!({"ids": [first, fourth], "delete_insights": true});
    api.ok("POST", "dashboards/bulk_delete/", ids).await;
    assert_eq!(api.call("GET", &gone, Value::Null).await.0, 404);
    let back = api.ok("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(back["tiles"].as_array().unwrap().len(), 2);
    let old = "UPDATE dashboards SET deleted_at = now() - interval '25 hours' WHERE id = $1";
    let old = sqlx::query(old).bind(second.as_i64());
    old.execute(&api.context.postgres).await.unwrap();
    let recent = api.ok("GET", "dashboards/?deleted=true", Value::Null).await;
    assert_eq!(names(&recent), ["Fourth"]);
    let many: Vec<i64> = (1..=101).collect();
    for bad in [json!({}), json!({"ids": []}), json!({"ids": many})] {
        let status = api.call("POST", "dashboards/bulk_delete/", bad).await.0;
        assert_eq!(status, 400);
    }
    // Not those of others.
    let path = format!("/api/projects/{}/dashboards/bulk_delete/", api.foreign.id);
    let auth = format!("Test {}", api.foreign.id);
    let foreign = api
        .send(Some(&auth), "POST", &path, json!({"ids": [third]}))
        .await;
    assert_eq!(foreign.1["deleted"], json!([]));
}

#[tokio::test]
async fn shared_links() {
    let api = Api::start().await;
    let insight = api.insight("Secret plan").await;
    let dashboard =
        json!({"name": "Public", "tiles": [{"insight": insight["id"]}, {"text": {"body": "x"}}]});
    let dashboard = api.ok("POST", "dashboards/", dashboard).await;
    let path = format!("dashboards/{}/sharing/", dashboard["id"]);
    let off = api.ok("GET", &path, Value::Null).await;
    assert_eq!(
        (&off["enabled"], &off["access_token"]),
        (&json!(false), &Value::Null)
    );
    let on = api
        .ok(
            "PATCH",
            &path,
            json!({"enabled": true, "settings": {"noHeader": true}}),
        )
        .await;
    let token = on["access_token"].as_str().unwrap().to_owned();
    let open = async |token: &str| {
        api.send(None, "GET", &format!("/api/shared/{token}/"), Value::Null)
            .await
    };

    let (status, shown) = open(&token).await;
    assert_eq!(
        (status, &shown["dashboard"]["name"]),
        (200, &json!("Public"))
    );
    assert_eq!(shown["settings"]["noHeader"], true);
    assert!(!shown.to_string().contains("example.com"), "no people");
    let tiles = shown["dashboard"]["tiles"].as_array().unwrap();
    let tile = tiles
        .iter()
        .find(|tile| tile["insight"].is_object())
        .unwrap()["id"]
        .clone();
    let tile_path = format!("/api/shared/{token}/tiles/{tile}/");
    let result = api.send(None, "GET", &tile_path, Value::Null).await;
    assert_eq!(result.1["result"], json!([{"count": 7}]));
    // The page has it, unless its small values would take too much memory: then the page asks for
    // it alone, as above.
    let result = async || {
        let shown = open(&token).await.1;
        let tiles = shown["dashboard"]["tiles"].as_array().unwrap().clone();
        let tile = tiles.into_iter().find(|tile| tile["insight"].is_object());
        tile.unwrap()["insight"]["result"].clone()
    };
    assert_eq!(result().await, json!([{"count": 7}]));
    let heavy = "WITH heavy AS (SELECT jsonb_agg('{\"\": 1}'::jsonb) AS result \
             FROM generate_series(1, 60000)) \
         UPDATE insight_results SET answer = jsonb_build_object('result', heavy.result) \
         FROM heavy WHERE team_id = $1";
    let heavy = sqlx::query(heavy).bind(api.team.id);
    heavy.execute(&api.context.postgres).await.unwrap();
    assert_eq!(result().await, Value::Null);
    // A tile that exists, but on a dashboard that is not shared.
    let private = json!({"name": "Private", "tiles": [{"insight": insight["id"]}]});
    let private = api.ok("POST", "dashboards/", private).await;
    let foreign = private["tiles"][0]["id"].as_i64().unwrap();
    assert_ne!(json!(foreign), tile);
    let foreign = format!("/api/shared/{token}/tiles/{foreign}/");
    let foreign = api.send(None, "GET", &foreign, Value::Null).await;
    assert_eq!(foreign.0, 404, "a tile of another dashboard");

    // With a password.
    let made = api
        .ok(
            "POST",
            &format!("{path}passwords/"),
            json!({"raw_password": "open sesame", "note": "Press"}),
        )
        .await;
    assert_eq!(
        open(&token).await.1,
        json!({"password_required": true, "closed": false})
    );
    assert_eq!(api.send(None, "GET", &tile_path, Value::Null).await.0, 403);
    let unlock = format!("/api/shared/{token}/unlock/");
    assert_eq!(
        api.send(None, "POST", &unlock, json!({"password": "wrong one"}))
            .await
            .0,
        400
    );
    let (_, pass) = api
        .send(None, "POST", &unlock, json!({"password": "open sesame"}))
        .await;
    let pass = format!("Bearer {}", pass["pass"].as_str().unwrap());
    assert_eq!(
        api.send(Some(&pass), "GET", &tile_path, Value::Null)
            .await
            .0,
        200
    );
    let state = api.ok("GET", &path, Value::Null).await;
    assert_eq!(
        (
            &state["password_required"],
            &state["share_passwords"][0]["note"]
        ),
        (&json!(true), &json!("Press"))
    );
    assert!(!state.to_string().contains("argon2"));

    // A new address keeps the password, and the old one is gone.
    let renewed = api
        .ok("POST", &format!("{path}refresh/"), Value::Null)
        .await;
    let new = renewed["access_token"].as_str().unwrap();
    assert_eq!(open(&token).await.0, 404);
    assert_eq!(
        open(new).await.1,
        json!({"password_required": true, "closed": false})
    );
    assert_eq!(
        api.send(
            Some(&pass),
            "GET",
            &format!("/api/shared/{new}/tiles/{tile}/"),
            Value::Null
        )
        .await
        .0,
        403
    );
    api.ok(
        "DELETE",
        &format!("{path}passwords/{}/", made["id"]),
        Value::Null,
    )
    .await;
    // Without its last password the link lets in nobody, also after it was off and on again,
    // and with another address.
    let closed = json!({"password_required": true, "closed": true});
    assert_eq!(open(new).await.1, closed);
    for enabled in [false, true] {
        api.ok("PATCH", &path, json!({"enabled": enabled})).await;
    }
    let renewed = api
        .ok("POST", &format!("{path}refresh/"), Value::Null)
        .await;
    assert_eq!(renewed["password_required"], true);
    let new = renewed["access_token"].as_str().unwrap();
    assert_eq!(open(new).await.1, closed);
    let tile_path = format!("/api/shared/{new}/tiles/{tile}/");
    assert_eq!(api.send(None, "GET", &tile_path, Value::Null).await.0, 403);
    let unlock = format!("/api/shared/{new}/unlock/");
    let guess = json!({"password": "open sesame"});
    assert_eq!(api.send(None, "POST", &unlock, guess).await.0, 400);
    // Everybody comes in only when somebody says so.
    let everybody = json!({"password_required": false});
    let state = api.ok("PATCH", &path, everybody).await;
    assert_eq!(
        (&state["password_required"], &state["enabled"]),
        (&json!(false), &json!(true))
    );
    assert_eq!(open(new).await.1["password_required"], false);
    for _ in 0..12 {
        api.send(
            None,
            "POST",
            &format!("/api/shared/{new}/unlock/"),
            json!({"password": "x"}),
        )
        .await;
    }
    let made = api
        .ok("POST", &format!("{path}passwords/"), json!({}))
        .await;
    let mut last = 0;
    for _ in 0..11 {
        last = api
            .send(
                None,
                "POST",
                &format!("/api/shared/{new}/unlock/"),
                json!({"password": "x"}),
            )
            .await
            .0;
    }
    assert_eq!(last, 429, "guessing ends");
    let unlock = async |address: &str, password: &Value| {
        let mut request = Request::post(format!("/api/shared/{new}/unlock/"));
        let address = ClientAddress(address.parse().unwrap());
        request.extensions_mut().unwrap().insert(address);
        let body = json!({"password": password}).to_string();
        let request = request.body(Body::from(body)).unwrap();
        let response = api.router.clone().oneshot(request).await.unwrap();
        response.status().as_u16()
    };
    assert_eq!(unlock("192.0.2.1", &made["password"]).await, 200, "others");
    for host in 0..10 {
        let address = format!("2001:db8::{host}");
        assert_eq!(unlock(&address, &json!("x")).await, 400);
    }
    let same = unlock("2001:db8::ffff", &made["password"]).await;
    assert_eq!(same, 429, "one network counts as one");
    api.ok("PATCH", &path, json!({"enabled": false})).await;
    assert_eq!(open(new).await.0, 404);

    // A recording is only told apart: `app_replay` has what it shows.
    let recording = "0123456789abcdef0123456789abcdef";
    sqlx::query(
        "INSERT INTO shared_links (token, team_id, recording_session_id, enabled) \
         SELECT $1, team_id, 's', true FROM shared_links WHERE token = $2",
    )
    .bind(recording)
    .bind(new)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let (status, shown) = open(recording).await;
    assert_eq!((status, &shown["recording"]), (200, &json!(true)));
    let tile = format!("/api/shared/{recording}/tiles/0/");
    assert_eq!(api.send(None, "GET", &tile, Value::Null).await.0, 404);

    // An insight alone, and one that was deleted.
    let path = format!("insights/{}/", insight["short_id"].as_str().unwrap());
    let on = api
        .ok(
            "PATCH",
            &format!("{path}sharing/"),
            json!({"enabled": true}),
        )
        .await;
    let token = on["access_token"].as_str().unwrap();
    assert_eq!(open(token).await.1["insight"]["name"], "Secret plan");
    assert_eq!(
        api.send(
            None,
            "GET",
            &format!("/api/shared/{token}/tiles/0/"),
            Value::Null
        )
        .await
        .0,
        200
    );
    // The same rule as for dashboards.
    let passwords = format!("{path}sharing/passwords/");
    let made = api.ok("POST", &passwords, json!({})).await;
    let gone = format!("{passwords}{}/", made["id"]);
    api.ok("DELETE", &gone, Value::Null).await;
    assert_eq!(open(token).await.1["closed"], true);
    let everybody = json!({"password_required": false});
    api.ok("PATCH", &format!("{path}sharing/"), everybody).await;
    assert_eq!(open(token).await.1["insight"]["name"], "Secret plan");
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(open(token).await.0, 404);
}

#[tokio::test]
async fn search_and_home() {
    let api = Api::start().await;
    let insight = api.insight("Revenue by plan").await;
    api.insight("Plan").await;
    let dashboard = api
        .ok(
            "POST",
            "dashboards/",
            json!({"name": "Plans", "description": "x"}),
        )
        .await;
    sqlx::query("INSERT INTO cohorts (project_id, name) VALUES ($1, 'On a plan')")
        .bind(api.team.project_id)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let found = api.ok("GET", "search/?q=plan", Value::Null).await;
    let names: Vec<_> = found["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["type"].as_str().unwrap(),
                row["extra_fields"]["name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            ("insight", "Plan"),
            ("dashboard", "Plans"),
            ("insight", "Revenue by plan"),
            ("cohort", "On a plan")
        ]
    );
    let one = api
        .ok("GET", "search/?q=plan&entities=cohort", Value::Null)
        .await;
    assert_eq!(one["counts"], json!({"cohort": 1}));

    // Things of other modules.
    for sql in [
        "INSERT INTO recording_playlists (team_id, short_id, name) VALUES ($1, 'pl1', 'Lost carts')",
        "INSERT INTO early_access_features (team_id, name, stage) VALUES ($1, 'New cart', 'beta')",
        "WITH flag AS (INSERT INTO feature_flags (team_id, key) VALUES ($1, 'exp-1') RETURNING id)
         INSERT INTO experiments (team_id, feature_flag_id, name) SELECT $1, id, 'Short cart' FROM flag",
        "INSERT INTO surveys (id, team_id, name) VALUES (gen_random_uuid(), $1, 'Why no cart?')",
        "INSERT INTO error_issues (id, team_id, name, description)
         VALUES (gen_random_uuid(), $1, 'TypeError', 'cart is undefined')",
        "INSERT INTO ai_prompts (team_id, name, version, prompt, description)
         VALUES ($1, 'cart-help', 1, '\"a\"', 'x'), ($1, 'cart-help', 2, '\"b\"', NULL)",
    ] {
        let insert = sqlx::query(sql).bind(api.team.id);
        insert.execute(&api.context.postgres).await.unwrap();
    }
    let found = api.ok("GET", "search/?q=cart", Value::Null).await;
    let ids = found["results"].as_array().unwrap().iter();
    let ids: Vec<_> = ids.map(|row| (&row["type"], &row["result_id"])).collect();
    assert_eq!(ids.len(), 6, "{found}");
    assert!(ids.contains(&(&json!("prompt"), &json!("cart-help"))));
    assert!(ids.contains(&(&json!("session_recording_playlist"), &json!("pl1"))));

    api.ok(
        "PATCH",
        &format!("insights/{}/", insight["id"]),
        json!({"favorited": true}),
    )
    .await;
    api.ok(
        "POST",
        "insights/viewed/",
        json!({"insight_ids": [insight["id"]]}),
    )
    .await;
    let home = api
        .ok(
            "PATCH",
            "home/",
            json!({"primary_dashboard": dashboard["id"]}),
        )
        .await;
    assert_eq!(home["primary_dashboard"], dashboard["id"]);
    assert_eq!(home["recent_insights"][0]["id"], insight["id"]);
    assert_eq!(home["favorite_insights"][0]["id"], insight["id"]);
    assert_eq!(home["dashboards"][0]["name"], "Plans");
    // Only for the caller. The project has a dashboard for all others.
    assert_eq!(home["own_dashboard"], dashboard["id"]);
    assert_eq!(home["project_dashboard"], Value::Null);
    let general = api
        .ok("POST", "dashboards/", json!({"name": "General"}))
        .await;
    let home = api
        .ok(
            "PATCH",
            "home/",
            json!({"project_dashboard": general["id"]}),
        )
        .await;
    assert_eq!(home["primary_dashboard"], dashboard["id"]);
    let home = api.ok("PATCH", "home/", json!({"use_project": true})).await;
    assert_eq!(home["primary_dashboard"], general["id"]);
    let home = api
        .ok("PATCH", "home/", json!({"primary_dashboard": null}))
        .await;
    assert_eq!(home["primary_dashboard"], Value::Null, "wants none");
    for wrong in [json!(1), json!("x")] {
        let body = json!({"primary_dashboard": wrong});
        assert_eq!(api.call("PATCH", "home/", body).await.0, 400);
    }
    let own = json!({"primary_dashboard": dashboard["id"], "project_dashboard": null});
    api.ok("PATCH", "home/", own).await;
    api.ok(
        "DELETE",
        &format!("dashboards/{}/", dashboard["id"]),
        Value::Null,
    )
    .await;
    assert_eq!(
        api.ok("GET", "home/", Value::Null).await["primary_dashboard"],
        Value::Null
    );
}

/// A second environment shows what the main one has, with its own data.
#[tokio::test]
async fn child_environments() {
    let api = Api::start().await;
    let child = {
        let id: i64 = sqlx::query_scalar("SELECT nextval('teams_id_seq')")
            .fetch_one(&api.context.postgres)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO teams (id, project_id, name, api_token) VALUES ($1, $2, 'Child', $3)",
        )
        .bind(id)
        .bind(api.team.project_id)
        .bind(format!("phc_test_{id}"))
        .execute(&api.context.postgres)
        .await
        .unwrap();
        Team {
            project_id: api.team.project_id,
            ..testing::team(id)
        }
    };
    let mut context = testing::context_with(vec![api.team.clone(), child.clone()]);
    context.query = Arc::new(api.queries.clone());
    let both = Api {
        router: app_product::routes()
            .split_for_parts()
            .0
            .with_state(context.clone()),
        context,
        queries: api.queries.clone(),
        team: child.clone(),
        foreign: api.foreign.clone(),
    };
    let insight = api.insight("Shared").await;
    let path = format!(
        "insights/{}/?refresh=blocking",
        insight["short_id"].as_str().unwrap()
    );
    assert_eq!(both.ok("GET", &path, Value::Null).await["name"], "Shared");
    assert_eq!(api.queries.requests.lock().unwrap()[0].0, child.id);
}

/// Filters, SQL, people and errors stay inside. Only the shared object is readable.
#[tokio::test]
async fn shared_links_keep_secrets() {
    let api = Api::start().await;
    let person = json!([{"key": "email", "type": "person", "value": "ceo@customer.example"}]);
    let trends = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery",
        "series": [{"kind": "EventsNode", "event": "paid", "properties": person}],
        "properties": {"type": "AND", "values": [{"type": "AND", "values": person}]},
        "trendsFilter": {"display": "BoldNumber"}}});
    let sql = json!({"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery",
        "query": "SELECT 1 FROM events WHERE properties.secret_column = 2",
        "variables": {"v": {"code_name": "secret_variable", "value": "x"}}}});
    let mut tiles = vec![];
    for (name, query) in [("Paid", &trends), ("Table", &sql)] {
        let body = json!({"name": name, "query": query, "tags": ["internal-tag"]});
        let insight = api.ok("POST", "insights/", body).await;
        tiles.push(json!({"insight": insight["id"],
            "filters_overrides": {"properties": person}}));
    }
    let body = json!({"name": "Public", "tiles": tiles, "tags": ["internal-tag"],
        "filters": {"properties": person, "interval": "week"}});
    let dashboard = api.ok("POST", "dashboards/", body).await;
    let path = format!("dashboards/{}/sharing/", dashboard["id"]);
    let on = api.ok("PATCH", &path, json!({"enabled": true})).await;
    let token = on["access_token"].as_str().unwrap();
    let link = format!("/api/shared/{token}/");
    let (_, shown) = api.send(None, "GET", &link, Value::Null).await;
    let first = &shown["dashboard"]["tiles"][0]["insight"]["query"]["source"];
    assert_eq!(
        first["trendsFilter"]["display"], "BoldNumber",
        "still drawn the same"
    );
    assert_eq!(first["interval"], "week", "as the dashboard has it");
    assert_eq!(first["series"][0]["event"], "paid");
    let text = shown.to_string();
    for secret in [
        "customer.example",
        "secret_column",
        "secret_variable",
        "internal-tag",
        "user1@example.com",
        "created_by",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    // The queries themselves run with all filters.
    for tile in shown["dashboard"]["tiles"].as_array().unwrap() {
        let (status, _) = api
            .send(
                None,
                "GET",
                &format!("{link}tiles/{}/", tile["id"]),
                Value::Null,
            )
            .await;
        assert_eq!(status, 200);
    }
    let asked = api.queries.requests.lock().unwrap().clone();
    assert!(asked.iter().all(|(team, request)| {
        *team == api.team.id
            && request.filters_override.as_ref().unwrap()["properties"]
                .to_string()
                .contains("customer")
    }));
    // Visitors cannot choose what is calculated.
    let over = format!("{link}?filters_override=%7B%22date_from%22%3A%22all%22%7D");
    let (_, again) = api.send(None, "GET", &over, Value::Null).await;
    assert!(!again.to_string().contains("date_from"));
    for (method, rest) in [
        ("POST", ""),
        ("PATCH", ""),
        ("DELETE", ""),
        ("POST", "tiles/1/"),
    ] {
        let (status, _) = api
            .send(None, method, &format!("{link}{rest}"), json!({}))
            .await;
        assert_eq!(status, 405, "{method} {rest}");
    }
}

#[tokio::test]
async fn sharing_needs_access() {
    let api = Api::start().await;
    let dashboard = api.ok("POST", "dashboards/", json!({"name": "Ours"})).await;
    let insight = api.insight("Ours").await;
    let on = json!({"enabled": true});
    for rest in [
        format!("dashboards/{}/sharing/", dashboard["id"]),
        format!("insights/{}/sharing/", insight["id"]),
    ] {
        let ours = format!("/api/projects/{}/{rest}", api.team.id);
        let theirs = format!("/api/projects/{}/{rest}", api.foreign.id);
        let (owner, stranger) = (
            format!("Test {} readonly", api.team.id),
            format!("Test {}", api.foreign.id),
        );
        for (auth, path, expected) in [
            (None, &ours, 401),
            (Some(owner.as_str()), &ours, 403),
            (Some(stranger.as_str()), &ours, 404),
            // The object of one project through the address of another.
            (Some(stranger.as_str()), &theirs, 404),
        ] {
            let (status, _) = api.send(auth, "PATCH", path, on.clone()).await;
            assert_eq!(status, expected, "{auth:?} {path}");
        }
        for (body, attr) in [
            (json!({"enabled": "yes"}), "enabled"),
            (json!({"settings": []}), "settings"),
        ] {
            let (status, answer) = api.call("PATCH", &rest, body).await;
            assert_eq!((status, &answer["attr"]), (400, &json!(attr)));
        }
        let short = json!({"raw_password": "short"});
        assert_eq!(
            api.call("POST", &format!("{rest}passwords/"), short)
                .await
                .0,
            400
        );
        assert_eq!(
            api.call("DELETE", &format!("{rest}passwords/1/"), Value::Null)
                .await
                .0,
            404
        );
    }
}

/// The small endpoints that PostHog's tools use.
#[tokio::test]
async fn single_tiles() {
    let api = Api::start().await;
    let insight = api.insight("One").await;
    let other = api
        .ok("POST", "dashboards/", json!({"name": "Other"}))
        .await;
    let path = format!("dashboards/{}/", other["id"]);
    let post =
        async |rest: &str, body: Value| api.call("POST", &format!("{path}{rest}/"), body).await;

    let add = json!({"insight_id": insight["id"]});
    let (status, first) = post("add_insight", add.clone()).await;
    assert_eq!((status, &first["insight"]["name"]), (200, &json!("One")));
    assert_eq!(
        post("add_insight", add).await.1["id"],
        first["id"],
        "only once"
    );
    let (status, text) = post("create_text_tile", json!({"body": "# Hi", "color": "blue"})).await;
    assert_eq!(
        (status, &text["text"]["body"], &text["color"]),
        (201, &json!("# Hi"), &json!("blue"))
    );
    let change = json!({"tile_id": text["id"], "body": "Bye"});
    let (_, changed) = post("update_text_tile", change).await;
    assert_eq!(
        (&changed["text"]["body"], &changed["color"]),
        (&json!("Bye"), &json!("blue"))
    );

    let order = json!({"tile_order": [text["id"], first["id"]], "layout": "two_column"});
    let (_, sorted) = post("reorder_tiles", order).await;
    let places = sorted["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tile| &tile["layouts"]["sm"]);
    let places: Vec<_> = places
        .map(|place| (place["x"].clone(), place["y"].clone()))
        .collect();
    assert_eq!(places, [(json!(0), json!(0)), (json!(6), json!(0))]);
    assert_eq!(sorted["tiles"][0]["id"], text["id"]);

    let foreign = api
        .ok(
            "POST",
            "dashboards/",
            json!({"name": "Third", "tiles": [{"text": {"body": "x"}}]}),
        )
        .await;
    let foreign = &foreign["tiles"][0]["id"];
    for (rest, body, expected) in [
        ("add_insight", json!({}), 400),
        ("add_insight", json!({"insight_id": 1}), 400),
        ("create_text_tile", json!({"body": " "}), 400),
        (
            "update_text_tile",
            json!({"tile_id": first["id"], "body": "x"}),
            400,
        ),
        (
            "update_text_tile",
            json!({"tile_id": foreign, "body": "x"}),
            404,
        ),
        ("delete_tile", json!({"tile_id": foreign}), 404),
        (
            "reorder_tiles",
            json!({"tile_order": [first["id"], first["id"]]}),
            400,
        ),
        ("reorder_tiles", json!({"tile_order": [foreign]}), 404),
        (
            "reorder_tiles",
            json!({"tile_order": [first["id"]], "layout": "round"}),
            400,
        ),
        ("delete_tile", json!({"tile_id": first["id"]}), 204),
    ] {
        assert_eq!(post(rest, body.clone()).await.0, expected, "{rest} {body}");
    }
    let left = api.ok("GET", &path, Value::Null).await;
    assert_eq!(left["tiles"].as_array().unwrap().len(), 1);

    let from = json!({"fromDashboardId": other["id"], "tileId": text["id"]});
    let target = api.ok("POST", "dashboards/", json!({"name": "Copy"})).await;
    let copy = format!("dashboards/{}/copy_tile/", target["id"]);
    assert_eq!(
        api.ok("POST", &copy, from).await["tiles"][0]["text"]["body"],
        "Bye"
    );

    let theirs = format!("/api/projects/{}/{path}delete_tile/", api.team.id);
    let stranger = format!("Test {}", api.foreign.id);
    let body = json!({"tile_id": text["id"]});
    assert_eq!(
        api.send(Some(&stranger), "POST", &theirs, body.clone())
            .await
            .0,
        404
    );
    let reader = format!("Test {} readonly", api.team.id);
    assert_eq!(api.send(Some(&reader), "POST", &theirs, body).await.0, 403);
}

#[tokio::test]
async fn an_organisation_can_turn_links_off() {
    let context = testing::context();
    testing::seed(&context).await;
    let mut team = testing::new_team(&context).await;
    let organization = testing::own_organization(&context, &team).await;
    team.organization_id = organization;
    let api = Api::with(&context, team).await;
    let insight = api.insight("Shared").await;
    let path = format!("insights/{}/sharing/", insight["id"]);
    let on = json!({"enabled": true});
    let link = api.ok("PATCH", &path, on.clone()).await;
    let link = format!("/api/shared/{}/", link["access_token"].as_str().unwrap());
    let set = async |allowed: bool| {
        sqlx::query("UPDATE organizations SET allow_publicly_shared_resources = $2 WHERE id = $1")
            .bind(organization)
            .bind(allowed)
            .execute(&api.context.postgres)
            .await
            .unwrap();
    };
    set(false).await;
    assert_eq!(api.send(None, "GET", &link, Value::Null).await.0, 404);
    let now = api.ok("GET", &path, Value::Null).await;
    assert_eq!(now["enabled"], false);
    let (status, refused) = api.call("PATCH", &path, on).await;
    assert_eq!(status, 403);
    assert!(refused["detail"].as_str().unwrap().contains("Public links"));
    set(true).await;
    assert_eq!(api.send(None, "GET", &link, Value::Null).await.0, 200);
    api.ok("PATCH", &path, json!({"enabled": false})).await;
    set(false).await;
    api.ok("PATCH", &path, json!({"enabled": false})).await;
}

/// What the copy from PostHog could not read is said until someone has checked it.
#[tokio::test]
async fn copied_in_part() {
    let api = Api::start().await;
    let query = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "series": []}});
    let made = api.ok("POST", "insights/", json!({"query": query})).await;
    assert_eq!(made["import_loss"], Value::Null);
    let lost = json!([{"path": "properties[0]", "message": "missing"}]);
    sqlx::query("UPDATE insights SET imported_filters = $2 WHERE id = $1")
        .bind(made["id"].as_i64())
        .bind(json!({"outcome": "kept_only", "lost": lost, "query": query}))
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let one = format!("insights/{}/", made["short_id"].as_str().unwrap());
    for (body, loss) in [
        (json!({"query": query, "copy_of": made["id"]}), &lost),
        (json!({"query": query}), &Value::Null),
    ] {
        let copy = api.ok("POST", "insights/", body).await;
        assert_eq!(&copy["import_loss"], loss);
    }
    let board = api
        .ok("POST", "dashboards/", json!({"name": "Board"}))
        .await;
    let on_board = json!({"dashboards": [board["id"]]});
    api.ok("PATCH", &one, on_board).await;
    let body = json!({"use_dashboard": board["id"], "duplicate_tiles": true});
    let copy = api.ok("POST", "dashboards/", body).await;
    for board in [&board, &copy] {
        let path = format!("dashboards/{}/", board["id"]);
        let opened = api.ok("GET", &path, Value::Null).await;
        assert_eq!(opened["tiles"][0]["insight"]["import_loss"], lost);
    }
    // A dashboard can have lost a part of its own filters, for all its tiles.
    let whole = api.ok("POST", "insights/", json!({"query": query})).await;
    let body = json!({"name": "Two", "filters": {"date_from": "-7d", "import_loss": lost}});
    let two = api.ok("POST", "dashboards/", body).await;
    let two = format!("dashboards/{}/", two["id"]);
    let tiles = json!({"tiles": [{"insight": whole["id"]}]});
    let opened = api.ok("PATCH", &two, tiles).await;
    assert_eq!(opened["tiles"][0]["insight"]["import_loss"], lost);
    let filters = json!({"filters": {"date_from": "-7d", "import_loss": lost}});
    let opened = api.ok("PATCH", &two, filters).await;
    assert_eq!(opened["tiles"][0]["insight"]["import_loss"], Value::Null);
    // Visitors of a link learn that something is missing, and not what.
    let path = format!("dashboards/{}/sharing/", board["id"]);
    let on = api.ok("PATCH", &path, json!({"enabled": true})).await;
    let link = format!("/api/shared/{}/", on["access_token"].as_str().unwrap());
    let (_, shown) = api.send(None, "GET", &link, Value::Null).await;
    let tile = &shown["dashboard"]["tiles"][0];
    assert_eq!(tile["insight"]["import_loss"], json!([]));
    // Other colours are no answer to the note.
    for (change, loss) in [
        (json!({"query": query}), &lost),
        (json!({"import_loss": null}), &Value::Null),
    ] {
        api.ok("PATCH", &one, change).await;
        let opened = api.ok("GET", &one, Value::Null).await;
        assert_eq!(&opened["import_loss"], loss);
    }
}

#[tokio::test]
async fn looks_of_dashboards() {
    let api = Api::start().await;
    let theme = json!({"name": "Ours", "colors": ["#ff0000", "#00f"]});
    let theme = api.ok("POST", "data_color_themes/", theme).await;
    let options = json!([{"id": "o1", "value": ["pro"], "label": "Pro", "operator": "exact"}]);
    let filter = json!({"name": "Plan", "property_name": "plan", "type": "manual-options",
        "options": options, "contexts": ["dashboards"]});
    let filter = api.ok("POST", "quick_filters/", filter).await;
    let auto = json!({"name": "Country", "property_name": "$geoip_country_code",
        "type": "auto-discovery", "options": options, "contexts": ["logs-filters", "dashboards"]});
    let auto = api.ok("POST", "quick_filters/", auto).await;
    assert_eq!(auto["options"], json!([]), "nobody would see them");
    let list = api
        .ok("GET", "quick_filters/?context=logs-filters", Value::Null)
        .await;
    assert_eq!(names(&list), ["Country"]);
    let list = api.ok("GET", "quick_filters/", Value::Null).await;
    assert_eq!(list["count"], 2);

    let insight = api.insight("Visitors").await;
    let colors = json!([{"breakdownValue": "Chrome", "breakdownType": "event",
        "breakdownProperty": "event::$browser", "colorToken": "preset-5", "source": "manual"}]);
    let gone = "00000000-0000-4000-8000-000000000009";
    let board = json!({"name": "Look", "breakdown_colors": colors,
        "data_color_theme_id": theme["id"], "quick_filter_ids": [auto["id"], gone, filter["id"]],
        "tiles": [{"insight": insight["id"], "transparent_background": true, "badge": "winner"}]});
    let board = api.ok("POST", "dashboards/", board).await;
    assert_eq!(board["breakdown_colors"], colors);
    assert_eq!(board["data_color_theme_id"], theme["id"]);
    assert_eq!(board["quick_filter_ids"], json!([auto["id"], filter["id"]]));
    let tile = &board["tiles"][0];
    assert_eq!(tile["badge"], "winner");
    assert_eq!(tile["transparent_background"], true);
    let copy = json!({"use_dashboard": board["id"]});
    let copy = api.ok("POST", "dashboards/", copy).await;
    for key in [
        "breakdown_colors",
        "data_color_theme_id",
        "quick_filter_ids",
    ] {
        assert_eq!(copy[key], board[key], "{key}");
    }
    assert_eq!(copy["tiles"][0]["badge"], "winner");

    // A shared page can draw it, and learns nothing else.
    let sharing = format!("dashboards/{}/sharing/", board["id"]);
    let link = api.ok("PATCH", &sharing, json!({"enabled": true})).await;
    let shared = format!("/api/shared/{}/", link["access_token"].as_str().unwrap());
    let shared = api.send(None, "GET", &shared, Value::Null).await.1;
    assert_eq!(shared["dashboard"]["breakdown_colors"], colors);
    assert_eq!(shared["dashboard"]["data_color_theme_id"], theme["id"]);
    assert_eq!(shared["dashboard"]["tiles"][0]["badge"], "winner");
    let shown = json!([{"id": theme["id"], "colors": theme["colors"]}]);
    assert_eq!(shared["themes"], shown);
    for secret in ["Ours", "Plan", "geoip"] {
        assert!(!shared.to_string().contains(secret), "{shared}");
    }

    let path = format!("dashboards/{}/", board["id"]);
    for bad in [
        json!({"breakdown_colors": {"Chrome": "preset-1"}}),
        json!({"breakdown_colors": [{"breakdownValue": "Chrome", "colorToken": "#ff0000"}]}),
        json!({"breakdown_colors": [{"colorToken": "preset-1"}]}),
        json!({"data_color_theme_id": 999_999_999}),
        json!({"quick_filter_ids": "all"}),
        json!({"tiles": [{"id": tile["id"], "badge": "gold"}]}),
    ] {
        assert_eq!(api.call("PATCH", &path, bad.clone()).await.0, 400, "{bad}");
    }
    let tiles = json!([{"id": tile["id"], "color": "red"}]);
    let changed = api.ok("PATCH", &path, json!({"tiles": tiles})).await;
    assert_eq!(changed["tiles"][0]["badge"], "winner", "it stays");
    let tiles = json!([{"id": tile["id"], "badge": null, "transparent_background": false}]);
    let changed = api.ok("PATCH", &path, json!({"tiles": tiles})).await;
    assert_eq!(changed["tiles"][0]["badge"], Value::Null);
    assert_eq!(changed["breakdown_colors"], colors, "it stays");

    let one = format!("quick_filters/{}/", filter["id"].as_str().unwrap());
    let empty = json!({"options": []});
    assert_eq!(api.call("PATCH", &one, empty).await.0, 400);
    let renamed = api.ok("PATCH", &one, json!({"name": "Tier"})).await;
    assert_eq!(
        (&renamed["name"], &renamed["options"]),
        (&json!("Tier"), &options)
    );
    for bad in [
        json!({"name": "x", "property_name": "y", "contexts": ["dashboards"]}),
        json!({"name": "x", "property_name": "y", "contexts": [], "type": "auto-discovery"}),
        json!({"name": "x", "property_name": "y", "contexts": ["dashboards"],
            "options": [{"id": "1", "label": "x", "operator": "exact", "value": 5}]}),
    ] {
        let status = api.call("POST", "quick_filters/", bad.clone()).await.0;
        assert_eq!(status, 400, "{bad}");
    }
    let wrong = json!({"name": "x", "colors": ["red"]});
    assert_eq!(api.call("POST", "data_color_themes/", wrong).await.0, 400);
    api.ok("DELETE", &one, Value::Null).await;
    let theme = format!("data_color_themes/{}/", theme["id"]);
    api.ok("DELETE", &theme, Value::Null).await;
    let left = api.ok("GET", &path, Value::Null).await;
    assert_eq!(left["quick_filter_ids"], json!([auto["id"]]));
    assert_eq!(left["data_color_theme_id"], Value::Null);

    // Not those of others.
    let auth = format!("Test {}", api.foreign.id);
    let id = auto["id"].as_str().unwrap();
    let foreign = format!("/api/projects/{}/quick_filters/{id}/", api.foreign.id);
    let answer = api.send(Some(&auth), "DELETE", &foreign, Value::Null).await;
    assert_eq!(answer.0, 404);
}

fn thing(kind: &str, id: &Value) -> Value {
    let id = id.as_str().map_or_else(|| id.to_string(), str::to_owned);
    json!({"type": kind, "ref": id, "name": "Old name", "href": format!("{kind}/{id}")})
}

#[tokio::test]
async fn all_tags_of_a_project() {
    let api = Api::start().await;
    assert_eq!(api.ok("GET", "tags/", Value::Null).await, json!([]));
    let insight = json!({"name": "a", "query": trends(), "tags": ["growth", "web"]});
    api.ok("POST", "insights/", insight).await;
    let dashboard = json!({"name": "b", "tags": ["growth", "board"]});
    api.ok("POST", "dashboards/", dashboard).await;
    let gone = json!({"name": "c", "tags": ["gone"]});
    let gone = api.ok("POST", "dashboards/", gone).await;
    api.ok(
        "DELETE",
        &format!("dashboards/{}/", gone["id"]),
        Value::Null,
    )
    .await;
    for (tag, project) in [
        ("Signup", api.team.project_id),
        ("elsewhere", api.foreign.project_id),
    ] {
        sqlx::query("INSERT INTO event_definitions (project_id, name, tags) VALUES ($1, 'x', $2)")
            .bind(project)
            .bind(vec![tag])
            .execute(&api.context.postgres)
            .await
            .unwrap();
    }
    let tags = api.ok("GET", "tags/", Value::Null).await;
    assert_eq!(tags, json!(["board", "growth", "Signup", "web"]));

    let path = format!("/api/projects/{}/tags/", api.team.id);
    assert_eq!(api.send(None, "GET", &path, Value::Null).await.0, 401);
    let stranger = format!("Test {}", api.foreign.id);
    let refused = api.send(Some(&stranger), "GET", &path, Value::Null).await.0;
    assert!([403, 404].contains(&refused), "{refused}");
}

#[tokio::test]
async fn starred_and_recent_things() {
    let api = Api::start().await;
    let insight = api.insight("Sign-ups").await;
    let dashboard = api
        .ok("POST", "dashboards/", json!({"name": "Plans"}))
        .await;
    let page = json!({"type": "page", "ref": "sql", "name": "SQL", "href": "sql"});
    let things = [
        page.clone(),
        thing("insight", &insight["short_id"]),
        thing("dashboard", &dashboard["id"]),
    ];
    let mut ids = Vec::new();
    for thing in &things {
        ids.push(api.ok("POST", "starred/", thing.clone()).await["id"].clone());
        // Again changes nothing.
        let again = api.ok("POST", "starred/", thing.clone()).await;
        assert_eq!(&again["id"], ids.last().unwrap());
        api.ok("POST", "recent/", thing.clone()).await;
    }
    let starred = api.ok("GET", "starred/", Value::Null).await;
    assert_eq!(
        names(&starred),
        ["SQL", "Sign-ups", "Plans"],
        "names of now"
    );
    let recent = api.ok("GET", "recent/", Value::Null).await;
    assert_eq!(names(&recent), ["Plans", "Sign-ups", "SQL"]);
    api.ok("POST", "recent/", page).await;
    let recent = api.ok("GET", "recent/", Value::Null).await;
    assert_eq!(names(&recent), ["SQL", "Plans", "Sign-ups"]);

    let order = json!({"order": [ids[2], ids[0]]});
    api.ok("PATCH", "starred/", order).await;
    let starred = api.ok("GET", "starred/", Value::Null).await;
    assert_eq!(names(&starred), ["Plans", "SQL", "Sign-ups"]);

    // A key sees no names of kinds that it has no scope for.
    let person = json!({"type": "person", "ref": "7", "name": "kim@example.com", "href": "x"});
    api.ok("POST", "recent/", person).await;
    let key = format!("Test {} only=project,insight", api.team.id);
    for (list, expected) in [
        ("starred", vec!["SQL", "Sign-ups"]),
        ("recent", vec!["SQL", "Sign-ups"]),
    ] {
        let path = format!("/api/projects/{}/{list}/", api.team.id);
        let (status, seen) = api.send(Some(&key), "GET", &path, Value::Null).await;
        assert_eq!((status, names(&seen)), (200, expected));
    }
    let recent = api.ok("GET", "recent/", Value::Null).await;
    assert_eq!(names(&recent)[0], "kim@example.com");
    sqlx::query("DELETE FROM recent_items WHERE team_id = $1 AND type = 'person'")
        .bind(api.team.id)
        .execute(&api.context.postgres)
        .await
        .unwrap();

    // What is deleted is not shown any more.
    let path = format!("dashboards/{}/", dashboard["id"]);
    api.ok("DELETE", &path, Value::Null).await;
    api.ok("DELETE", &format!("starred/{}/", ids[0]), Value::Null)
        .await;
    let starred = api.ok("GET", "starred/", Value::Null).await;
    assert_eq!(names(&starred), ["Sign-ups"]);
    let recent = api.ok("GET", "recent/", Value::Null).await;
    assert_eq!(names(&recent), ["SQL", "Sign-ups"]);

    for bad in [
        json!({"type": "page", "name": "x", "href": "x"}),
        json!({"type": "page", "ref": "x", "name": "x", "href": "https://example.com"}),
        json!({"type": "page", "ref": "x", "name": "x", "href": "//example.com"}),
    ] {
        assert_eq!(api.call("POST", "starred/", bad).await.0, 400);
    }
    let auth = format!("Test {}", api.foreign.id);
    let path = format!("/api/projects/{}/starred/{}/", api.foreign.id, ids[1]);
    let foreign = api.send(Some(&auth), "DELETE", &path, Value::Null).await;
    assert_eq!(foreign.0, 404);
}

#[tokio::test]
async fn deleted_surveys_and_exports_are_nowhere() {
    let api = Api::start().await;
    let mut kept = Vec::new();
    for (kind, sql) in [
        (
            "survey",
            "INSERT INTO surveys (id, team_id, name)
             VALUES (gen_random_uuid(), $1, $2) RETURNING id::text",
        ),
        (
            "batch_export",
            "INSERT INTO batch_exports
                 (team_id, name, interval, format, bucket, region, credentials, exported_until)
             VALUES ($1, $2, 'day', 'parquet', 'b', 'r', '', now()) RETURNING id::text",
        ),
    ] {
        for name in ["Why cart", "Old cart"] {
            let id: String = sqlx::query_scalar(sql)
                .bind(api.team.id)
                .bind(name)
                .fetch_one(&api.context.postgres)
                .await
                .unwrap();
            let thing = thing(kind, &json!(id));
            api.ok("POST", "starred/", thing.clone()).await;
            api.ok("POST", "recent/", thing).await;
            kept.push((kind, id));
        }
    }
    let shown = async |path: &str| {
        let list = api.ok("GET", path, Value::Null).await;
        let rows = list["results"].as_array().unwrap().iter();
        // The search has the name among other fields.
        let name = |row: &Value| {
            let name = row["name"].as_str();
            name.or(row["extra_fields"]["name"].as_str())
                .map(str::to_owned)
        };
        let mut rows: Vec<String> = rows.filter_map(name).collect();
        rows.sort();
        rows
    };
    let folder = "folders/entries/?folder=Unfiled/Surveys";
    for path in ["search/?q=cart", "starred/", "recent/"] {
        let all = ["Old cart", "Old cart", "Why cart", "Why cart"];
        assert_eq!(shown(path).await, all, "{path}");
    }
    // Exports are in no folder.
    assert_eq!(shown(folder).await, ["Old cart", "Why cart"]);

    for table in ["surveys", "batch_exports"] {
        let sql = format!(
            "UPDATE {table} SET deleted_at = now() WHERE team_id = $1 AND name = 'Old cart'"
        );
        let gone = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(api.team.id);
        assert_eq!(
            gone.execute(&api.context.postgres)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
    }
    for path in ["search/?q=cart", "starred/", "recent/"] {
        assert_eq!(shown(path).await, ["Why cart", "Why cart"], "{path}");
    }
    assert_eq!(shown(folder).await, ["Why cart"]);
    // Nor can one be moved.
    let (kind, id) = &kept[1];
    let body = json!({"items": [{"type": kind, "ref": id}], "folder": "Growth"});
    let moved = api.ok("POST", "folders/move/", body).await;
    assert_eq!(moved["moved"], json!([]));
}

#[tokio::test]
async fn folders_hold_things() {
    let api = Api::start().await;
    let insight = api.insight("Sign-ups").await;
    let other = api.insight("Orders").await;
    let dashboard = api
        .ok("POST", "dashboards/", json!({"name": "Plans"}))
        .await;
    let short = insight["short_id"].clone();
    let entries = async |query: &str| {
        let path = format!("folders/entries/?{query}");
        api.ok("GET", &path, Value::Null).await
    };
    let unfiled = entries("folder=Unfiled/Insights").await;
    assert_eq!(names(&unfiled), ["Orders", "Sign-ups"]);

    api.ok("POST", "folders/", json!({"path": " Growth / Launch "}))
        .await;
    let twice = api
        .call("POST", "folders/", json!({"path": "Growth"}))
        .await;
    assert_eq!(twice.0, 400, "a folder brings those above it");
    // By the number too, which pages of insights know.
    let items = json!([
        {"type": "insight", "ref": insight["id"].to_string()},
        {"type": "dashboard", "ref": dashboard["id"].to_string()},
    ]);
    let moved = json!({"items": items, "folder": "Growth/Launch"});
    let moved = api.ok("POST", "folders/move/", moved).await;
    let expected = json!({"type": "insight", "ref": short, "from": "Unfiled/Insights"});
    assert!(
        moved["moved"].as_array().unwrap().contains(&expected),
        "{moved}"
    );
    let inside = entries("folder=Growth/Launch").await;
    assert_eq!(names(&inside), ["Plans", "Sign-ups"]);
    assert_eq!(names(&entries("folder=Growth").await), [""; 0]);
    let place = format!("folders/of/?type=insight&ref={}", short.as_str().unwrap());
    let place = api.ok("GET", &place, Value::Null).await;
    assert_eq!(place["folder"], "Growth/Launch");

    // A star of a folder goes with it.
    let star = json!({"type": "folder", "ref": "Growth/Launch", "name": "Launch", "href": ""});
    api.ok("POST", "starred/", star).await;
    let rename = json!({"path": "Growth", "to": "Marketing"});
    api.ok("PATCH", "folders/", rename).await;
    let all = api.ok("GET", "folders/", Value::Null).await;
    let all = all["results"].as_array().unwrap();
    assert_eq!(all[..2], [json!("Marketing"), json!("Marketing/Launch")]);
    let starred = api.ok("GET", "starred/", Value::Null).await;
    assert_eq!(starred["results"][0]["ref"], "Marketing/Launch");
    let place = json!({"path": "Marketing", "to": "Marketing/Launch/Deep"});
    assert_eq!(api.call("PATCH", "folders/", place).await.0, 400);
    let place = json!({"path": "Unfiled/Insights", "to": "Mine"});
    assert_eq!(api.call("PATCH", "folders/", place).await.0, 400);

    let link = json!({"type": "insight", "ref": other["short_id"], "folder": "Marketing"});
    let link = api.ok("POST", "folders/shortcuts/", link).await;
    let inside = entries("folder=Marketing").await;
    assert_eq!(names(&inside), ["Orders"]);
    assert_eq!(inside["results"][0]["shortcut"], link["id"]);
    let found = entries("search=orders").await;
    assert_eq!(
        names(&found),
        ["Orders", "Orders"],
        "itself and the shortcut"
    );
    assert_eq!(names(&entries("type=dashboard&mine=true").await), ["Plans"]);

    // The search knows folders too.
    let found = api.ok("GET", "search/?folder=launch", Value::Null).await;
    assert_eq!(found["results"].as_array().unwrap().len(), 2, "{found}");

    let gone = json!({"path": "Marketing/Launch"});
    let gone = api.ok("POST", "folders/delete/", gone).await;
    assert_eq!(gone["folders"], json!(["Marketing/Launch"]));
    assert_eq!(gone["moved"].as_array().unwrap().len(), 2);
    let inside = entries("folder=Marketing").await;
    assert_eq!(names(&inside), ["Orders", "Plans", "Sign-ups"]);
    let path = format!("folders/shortcuts/{}/", link["id"]);
    let auth = format!("Test {}", api.foreign.id);
    let theirs = format!("/api/projects/{}/{path}", api.foreign.id);
    let foreign = api.send(Some(&auth), "DELETE", &theirs, Value::Null).await;
    assert_eq!(foreign.0, 404);
    api.ok("DELETE", &path, Value::Null).await;

    let path = format!("/api/projects/{}/folders/", api.foreign.id);
    let (_, foreign) = api.send(Some(&auth), "GET", &path, Value::Null).await;
    assert_eq!(foreign["results"][0], "Unfiled");
    let path = format!("/api/projects/{}/folders/move/", api.foreign.id);
    let body = json!({"items": [{"type": "insight", "ref": short}], "folder": "Theirs"});
    let (_, moved) = api.send(Some(&auth), "POST", &path, body).await;
    assert_eq!(moved["moved"], json!([]));
}

#[tokio::test]
async fn folders_have_limits() {
    let api = Api::start().await;
    let insight = api.insight("Sign-ups").await;
    let item = json!([{"type": "insight", "ref": insight["short_id"]}]);
    let long = "a".repeat(199);
    // Several names that are fine alone, but not together.
    let deep = [long.as_str(); 6].join("/");
    let body = json!({"items": item, "folder": deep});
    assert_eq!(api.call("POST", "folders/move/", body).await.0, 400);
    let inside = format!("Old/{}", [long.as_str(); 4].join("/"));
    api.ok("POST", "folders/", json!({"path": inside})).await;
    let to = [long.as_str(); 2].join("/");
    let rename = json!({"path": "Old", "to": to});
    assert_eq!(api.call("PATCH", "folders/", rename).await.0, 400);

    // Moving things makes no more folders than there may be, but still uses those there are.
    sqlx::query(
        "INSERT INTO folders (project_id, path)
         SELECT $1, 'Folder ' || number FROM generate_series(1, 5000) number",
    )
    .bind(api.team.project_id)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let body = json!({"items": item, "folder": "One more"});
    assert_eq!(api.call("POST", "folders/move/", body).await.0, 400);
    let body = json!({"type": "insight", "ref": insight["short_id"], "folder": "One more"});
    assert_eq!(api.call("POST", "folders/shortcuts/", body).await.0, 400);
    let body = json!({"items": item, "folder": "Folder 7"});
    let moved = api.ok("POST", "folders/move/", body).await;
    assert_eq!(
        moved["moved"][0]["from"], "Unfiled/Insights",
        "the refused move did nothing"
    );
}

#[tokio::test]
async fn the_search_has_filters() {
    let api = Api::start().await;
    api.insight("Weekly revenue").await;
    api.insight("Weekly revenue, old").await;
    let plan = json!({"name": "Revenue", "description": "weekly"});
    api.ok("POST", "dashboards/", plan).await;
    sqlx::query("INSERT INTO cohorts (project_id, name) VALUES ($1, 'Weekly revenue people')")
        .bind(api.team.project_id)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let found = async |query: &str| {
        let found = api
            .ok("GET", &format!("search/?{query}"), Value::Null)
            .await;
        let results = found["results"].as_array().unwrap().iter();
        let names = results.map(|hit| hit["extra_fields"]["name"].as_str().unwrap().to_owned());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    };
    let all = [
        "Revenue",
        "Weekly revenue",
        "Weekly revenue people",
        "Weekly revenue, old",
    ];
    assert_eq!(found("q=revenue+weekly").await, all, "words in any order");
    assert_eq!(found("q=revenue&not_q=old").await, all[..3]);
    assert_eq!(found("q=revenue&entities=insight").await, [all[1], all[3]]);
    assert_eq!(
        found("q=revenue&not_entities=insight").await,
        [all[0], all[2]]
    );
    // User 1 has made all but the cohort.
    assert_eq!(found("created_by=me").await, [all[0], all[1], all[3]]);
    assert_eq!(found("created_by=user1@").await, [all[0], all[1], all[3]]);
    assert_eq!(found("q=revenue&not_created_by=me").await, [all[2]]);
    assert_eq!(found("name=weekly&not_name=old").await, all[1..3]);
    assert_eq!(found("folder=Dashboards").await, [all[0]]);
    assert_eq!(found("q=revenue&not_folder=Unfiled").await, [""; 0]);
    assert_eq!(found("q=revenue&entities=insight&limit=1").await.len(), 1);
}

#[tokio::test]
async fn reminders_are_those_of_the_person() {
    let api = Api::start().await;
    let time = "2036-01-04T09:00:00Z";
    let body = json!({"title": " Look at churn ", "next_at": time, "frequency": "weekly"});
    let made = api.ok("POST", "reminders/", body).await;
    assert_eq!(
        (&made["title"], &made["frequency"]),
        (&json!("Look at churn"), &json!("weekly"))
    );
    let path = format!("reminders/{}/", made["id"]);
    let changed = api.ok("PATCH", &path, json!({"frequency": "once"})).await;
    assert_eq!(
        (&changed["title"], &changed["frequency"]),
        (&made["title"], &json!("once"))
    );
    for bad in [
        json!({"title": "x"}),
        json!({"next_at": time}),
        json!({"title": "x", "next_at": "2020-01-01T00:00:00Z"}),
        json!({"title": "x", "next_at": time, "frequency": "hourly"}),
    ] {
        assert_eq!(api.call("POST", "reminders/", bad).await.0, 400);
    }
    let auth = format!("Test {}", api.foreign.id);
    let foreign = format!("/api/projects/{}/{path}", api.foreign.id);
    let foreign = api.send(Some(&auth), "DELETE", &foreign, Value::Null).await;
    assert_eq!(foreign.0, 404);
    api.ok("DELETE", &path, Value::Null).await;
    let left = api.ok("GET", "reminders/", Value::Null).await;
    assert_eq!(left["results"], json!([]));
}

#[tokio::test]
async fn filters_of_web_analytics_under_a_name() {
    let api = Api::start().await;
    let path = "web_analytics_filter_presets/";
    let filters = json!({"from": "-30d", "device": "mobile"});
    let first = json!({"name": " Phones ", "description": "Small ones", "filters": filters});
    let first = api.ok("POST", path, first).await;
    assert_eq!(first["name"], "Phones");
    assert_eq!(first["filters"], filters);
    assert_eq!(first["pinned"], false);
    api.ok("POST", path, json!({"name": "Germany"})).await;
    let list = api.ok("GET", path, Value::Null).await;
    assert_eq!(names(&list), ["Germany", "Phones"]);

    let one = format!("{path}{}/", first["short_id"].as_str().unwrap());
    let pinned = api.ok("PATCH", &one, json!({"pinned": true})).await;
    assert_eq!(pinned["filters"], filters, "it stays");
    let list = api.ok("GET", path, Value::Null).await;
    assert_eq!(names(&list), ["Phones", "Germany"]);
    let found = format!("{path}?search=small");
    let found = api.ok("GET", &found, Value::Null).await;
    assert_eq!(names(&found), ["Phones"]);

    for bad in [
        json!({}),
        json!({"name": "  "}),
        json!({"name": "x", "filters": []}),
        json!({"name": "x", "pinned": "yes"}),
    ] {
        assert_eq!(api.call("POST", path, bad.clone()).await.0, 400, "{bad}");
    }

    // Not those of others.
    let auth = format!("Test {}", api.foreign.id);
    let foreign = format!("/api/projects/{}/{one}", api.foreign.id);
    for method in ["GET", "DELETE"] {
        let answer = api.send(Some(&auth), method, &foreign, Value::Null).await;
        assert_eq!(answer.0, 404, "{method}");
    }
    api.ok("DELETE", &one, Value::Null).await;
    assert_eq!(api.call("GET", &one, Value::Null).await.0, 404);
}
