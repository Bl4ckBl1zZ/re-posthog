//! Cohorts and actions against the lane's databases, with members worked out by hand.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::sync::Arc;

use app_core::context::Context;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams, RecordedJobs};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use chrono::{Duration, Utc};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

/// No cohort or action has this number. Small ones exist in a new database.
const MISSING: i64 = 999_999_999_999;

struct Api {
    app: Router,
    context: Context,
    jobs: RecordedJobs,
    team: Team,
    /// Another environment of the same project.
    sibling: Team,
    other: Team,
    persons: BTreeMap<&'static str, Uuid>,
}

/// Name, plan, and events as (name, days ago, amount).
type Person = (
    &'static str,
    &'static str,
    &'static [(&'static str, f64, i64)],
);

const PEOPLE: [Person; 5] = [
    (
        "ann",
        "pro",
        &[("buy", 1.0, 5), ("buy", 3.0, 5), ("buy", 20.0, 50)],
    ),
    ("bob", "free", &[("buy", 20.0, 5), ("view", 19.5, 0)]),
    ("cat", "pro", &[("view", 2.0, 0), ("buy", 1.0, 5)]),
    ("dan", "pro", &[]),
    ("eve", "free", &[("buy", 100.0, 5), ("buy", 2.0, 5)]),
];

impl Api {
    async fn new() -> Self {
        let mut context = testing::context();
        testing::seed(&context).await;
        let (team, other) = (
            testing::new_team(&context).await,
            testing::new_team(&context).await,
        );
        let mut sibling = testing::new_team(&context).await;
        sibling.project_id = team.project_id;
        sqlx::query("UPDATE teams SET project_id = $1 WHERE id = $2")
            .bind(team.project_id)
            .bind(sibling.id)
            .execute(&context.postgres)
            .await
            .unwrap();
        let teams = [&team, &sibling, &other].map(|team| Arc::new(team.clone()));
        let teams = FakeTeams(teams.to_vec());
        context.auth = Arc::new(FakeAuth(teams.clone()));
        context.teams = Arc::new(teams);
        let jobs = RecordedJobs::default();
        context.jobs = Arc::new(jobs.clone());
        context.query = Arc::new(Engine::new(
            context.postgres.clone(),
            Database::of(&context),
            context.teams.clone(),
            context.persons.clone(),
            1_000_000,
        ));
        let app = app_cohorts::routes().merge(app_flags::routes());
        let app = app.split_for_parts().0.with_state(context.clone());
        let mut api = Self {
            app,
            context,
            jobs,
            team,
            sibling,
            other,
            persons: BTreeMap::new(),
        };
        for (name, plan, events) in PEOPLE {
            let id = api.person(&api.team, name, plan).await;
            api.persons.insert(name, id);
            for (event, days, amount) in events {
                api.event(&api.team, id, event, *days, *amount).await;
            }
        }
        // Must never show up anywhere.
        let stranger = api.person(&api.other, "ann", "pro").await;
        api.event(&api.other, stranger, "buy", 1.0, 50).await;
        api
    }

    async fn person(&self, team: &Team, name: &str, plan: &str) -> Uuid {
        let properties = json!({"plan": plan, "email": format!("{name}@example.com")});
        let id: Uuid = sqlx::query_scalar(
            "WITH p AS (INSERT INTO persons (team_id, uuid, properties, created_at)
               VALUES ($1, gen_random_uuid(), $2, now()) RETURNING id, uuid),
             d AS (INSERT INTO person_distinct_ids (team_id, distinct_id, person_id)
               SELECT $1, $3, id FROM p) SELECT uuid FROM p",
        )
        .bind(team.id)
        .bind(&properties)
        .bind(name)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap();
        let row = json!({"team_id": team.id, "id": id, "properties": properties.to_string(),
            "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1,
            "is_deleted": 0});
        self.insert("persons", row).await;
        id
    }

    async fn event(&self, team: &Team, person: Uuid, event: &str, days: f64, amount: i64) {
        let time = Utc::now() - Duration::seconds((days * 86_400.0) as i64);
        let time = time.format("%Y-%m-%d %H:%M:%S").to_string();
        let row = json!({"team_id": team.id, "uuid": Uuid::new_v4(), "event": event,
            "distinct_id": "x", "timestamp": time, "created_at": time, "person_id": person,
            "person_mode": "full", "version": 1,
            "properties": json!({"amount": amount}).to_string()});
        self.insert("events", row).await;
    }

    async fn insert(&self, table: &str, row: Value) {
        let sql = format!("INSERT INTO {table} FORMAT JSONEachRow");
        let insert = self.context.clickhouse.statement(sql);
        let insert = insert.setting("max_partitions_per_insert_block", 0);
        insert.insert(row.to_string().into(), None).await.unwrap();
    }

    async fn request(
        &self,
        auth: Option<&str>,
        method: &str,
        path: &str,
        kind: &str,
        body: String,
    ) -> (u16, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(auth) = auth {
            request = request.header("authorization", auth);
        }
        let request = request.header("content-type", kind);
        let request = request.body(Body::from(body)).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or_default())
    }

    fn path(&self, rest: &str) -> String {
        format!("/api/projects/{}/{rest}", self.team.id)
    }

    fn auth(&self) -> String {
        format!("Test {},{}", self.team.id, self.sibling.id)
    }

    async fn call(&self, method: &str, rest: &str, body: Value) -> (u16, Value) {
        let (auth, body) = (self.auth(), body.to_string());
        let kind = "application/json";
        self.request(Some(&auth), method, &self.path(rest), kind, body)
            .await
    }

    async fn ok(&self, method: &str, rest: &str, body: Value) -> Value {
        let (status, body) = self.call(method, rest, body).await;
        assert!(
            (200..300).contains(&status),
            "{method} {rest}: {status} {body}"
        );
        body
    }

    async fn get(&self, rest: &str) -> Value {
        self.ok("GET", rest, Value::Null).await
    }

    /// The text of the error.
    async fn refused(&self, method: &str, rest: &str, body: Value) -> String {
        let (status, answer) = self.call(method, rest, body.clone()).await;
        assert_eq!(status, 400, "{body}: {answer}");
        answer["detail"].as_str().unwrap().to_owned()
    }

    async fn denied(&self, method: &str, rest: &str, body: Value) {
        for (auth, expected) in [
            (None, 401),
            (Some(format!("Test {}", self.other.id)), 404),
            (Some(format!("Test {} readonly", self.team.id)), 403),
        ] {
            if expected == 403 && method == "GET" {
                continue;
            }
            let kind = "application/json";
            let (status, _) = self
                .request(
                    auth.as_deref(),
                    method,
                    &self.path(rest),
                    kind,
                    body.to_string(),
                )
                .await;
            assert_eq!(status, expected, "{method} {rest}");
        }
        // A caller of another project finds nothing under their own address either.
        if rest.contains('/') {
            let path = format!("/api/projects/{}/{rest}", self.other.id);
            let auth = format!("Test {}", self.other.id);
            let kind = "application/json";
            let answer = self.request(Some(&auth), method, &path, kind, body.to_string());
            assert_eq!(answer.await.0, 404, "{method} {rest}");
        }
    }

    /// Runs all jobs that are waiting, and those that they add.
    async fn work(&self) {
        let handlers = app_cohorts::jobs();
        loop {
            let jobs = std::mem::take(&mut *self.jobs.0.lock().unwrap());
            if jobs.is_empty() {
                return;
            }
            for job in jobs {
                let handler = handlers.iter().find(|handler| handler.kind() == job.kind);
                let stop = CancellationToken::new();
                let result = handler.unwrap().run(&self.context, job.payload, stop).await;
                result.unwrap();
            }
        }
    }

    async fn dynamic(&self, name: &str, group: &str, values: Value) -> Value {
        let filters = json!({"properties": {"type": group, "values": values}});
        let body = json!({"name": name, "filters": filters});
        self.ok("POST", "cohorts/", body).await["id"].clone()
    }

    /// A static cohort of the persons behind a number of an insight.
    async fn behind(&self, name: &str, source: Value) -> Value {
        let query = json!({"kind": "ActorsQuery", "select": ["actor"], "source": source});
        let body = json!({"name": name, "is_static": true, "query": query});
        self.ok("POST", "cohorts/", body).await["id"].clone()
    }

    /// The names of the members, from the endpoint and from a query.
    async fn members(&self, id: &Value) -> Vec<&'static str> {
        let cohort = self.get(&format!("cohorts/{id}")).await;
        assert_eq!(cohort["last_error_message"], Value::Null);
        self.kept(id).await
    }

    /// The same for a cohort whose last calculation may have failed.
    async fn kept(&self, id: &Value) -> Vec<&'static str> {
        let page = self.get(&format!("cohorts/{id}/persons?limit=1000")).await;
        let listed: Vec<Uuid> = page["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|person| person["id"].as_str().unwrap().parse().unwrap())
            .collect();
        let cohort = self.get(&format!("cohorts/{id}")).await;
        assert_eq!(cohort["is_calculating"], false);
        assert_eq!(cohort["count"], listed.len(), "{cohort}");
        assert_eq!(page["count"], listed.len());
        let sql = format!("SELECT id FROM persons WHERE id IN COHORT {id} ORDER BY id");
        let request = QueryRequest {
            query: json!({"kind": "HogQLQuery", "query": sql}),
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        let found = self.context.query.run(self.team.id, request).await.unwrap();
        let found: Vec<(Uuid,)> = serde_json::from_value(found.results).unwrap();
        let mut found: Vec<Uuid> = found.into_iter().map(|(id,)| id).collect();
        let mut listed = listed;
        found.sort();
        listed.sort();
        assert_eq!(found, listed);
        let names = self.persons.iter();
        let names = names.filter(|(_, id)| listed.contains(id));
        let names: Vec<_> = names.map(|(name, _)| *name).collect();
        assert_eq!(names.len(), listed.len(), "somebody else is in it");
        names
    }
}

fn plan(plan: &str) -> Value {
    json!({"type": "person", "key": "plan", "operator": "exact", "value": [plan]})
}

fn did(kind: &str, change: Value) -> Value {
    let mut criterion = json!({"type": "behavioral", "key": "buy", "event_type": "events",
        "value": kind, "time_value": 30, "time_interval": "day"});
    let all = criterion.as_object_mut().unwrap();
    all.extend(change.as_object().unwrap().clone());
    criterion
}

#[tokio::test]
async fn dynamic_members() {
    let api = Api::new().await;
    let steps = json!([{"event": "buy", "properties":
        [{"key": "amount", "value": 50, "type": "event", "operator": "exact"}]}]);
    let action = api
        .ok(
            "POST",
            "actions/",
            json!({"name": "Big buy", "steps": steps}),
        )
        .await["id"]
        .clone();
    let big = json!([{"key": "amount", "value": 50, "type": "event", "operator": "exact"}]);
    let week = json!({"time_value": "7", "explicit_datetime": "-7d"});
    let recent = |kind| {
        did(
            kind,
            json!({"seq_time_value": 7, "seq_time_interval": "day"}),
        )
    };
    let not = |mut criterion: Value| {
        criterion["negation"] = true.into();
        criterion
    };
    let everybody = ["ann", "bob", "cat", "dan", "eve"];
    let cases: Vec<(&str, Value, Vec<&str>)> = vec![
        ("OR", json!([plan("pro")]), vec!["ann", "cat", "dan"]),
        ("AND", json!([plan("pro"), plan("free")]), vec![]),
        ("OR", json!([plan("pro"), plan("free")]), everybody.to_vec()),
        ("AND", json!([not(plan("pro"))]), vec!["bob", "eve"]),
        (
            "AND",
            json!([did("performed_event", week.clone())]),
            vec!["ann", "cat", "eve"],
        ),
        (
            "AND",
            json!([not(did("performed_event", week.clone()))]),
            vec!["bob", "dan"],
        ),
        (
            "AND",
            json!([did("performed_event", json!({"event_filters": big}))]),
            vec!["ann"],
        ),
        (
            "AND",
            json!([did(
                "performed_event",
                json!({"key": action, "event_type": "actions"})
            )]),
            vec!["ann"],
        ),
        (
            "AND",
            json!([did(
                "performed_event",
                json!({"explicit_datetime": "-25d", "explicit_datetime_to": "-15d"})
            )]),
            vec!["ann", "bob"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_multiple",
                json!({"operator": "gte", "operator_value": 2})
            )]),
            vec!["ann"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_multiple",
                json!({"operator": "exact", "operator_value": 1})
            )]),
            vec!["bob", "cat", "eve"],
        ),
        (
            "AND",
            json!([did("performed_event_first_time", week)]),
            vec!["cat"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_first_time",
                json!({"event_filters": big})
            )]),
            vec!["ann"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_sequence",
                json!({"key": "view", "seq_event": "buy",
                "seq_event_type": "events", "seq_time_value": 2, "seq_time_interval": "day"})
            )]),
            vec!["cat"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_sequence",
                json!({"key": "view", "seq_event": "buy",
                "seq_event_type": "events", "seq_time_value": 12, "seq_time_interval": "hour"})
            )]),
            vec![],
        ),
        (
            "AND",
            json!([recent("stopped_performing_event")]),
            vec!["bob"],
        ),
        (
            "AND",
            json!([recent("restarted_performing_event")]),
            vec!["eve"],
        ),
        (
            "AND",
            json!([did(
                "performed_event_regularly",
                json!({"operator": "gte", "operator_value": 1,
                "time_value": 1, "min_periods": 2, "total_periods": 7})
            )]),
            vec!["ann"],
        ),
        (
            "OR",
            json!([
                {"type": "AND", "values": [plan("pro"), not(did("performed_event", json!({})))]},
                {"type": "AND", "values": [plan("free"), did("performed_event", json!({"key": "view"}))]},
            ]),
            vec!["bob", "dan"],
        ),
    ];
    let mut made = vec![];
    for (index, (group, values, expected)) in cases.into_iter().enumerate() {
        let id = api
            .dynamic(&format!("Case {index}"), group, values.clone())
            .await;
        made.push((id, values, expected));
    }
    api.work().await;
    for (id, values, expected) in made {
        assert_eq!(api.members(&id).await, expected, "{values}");
    }
}

#[tokio::test]
async fn cohorts_in_cohorts_and_new_versions() {
    let api = Api::new().await;
    let pro = api.dynamic("Pro", "AND", json!([plan("pro")])).await;
    let ann = api.persons["ann"];
    let body = json!({"name": "Chosen", "is_static": true, "_create_static_person_ids": [ann]});
    let chosen = api.ok("POST", "cohorts", body).await["id"].clone();
    let inside = |id: &Value, negation: bool| json!({"type": "cohort", "key": "id", "value": id, "negation": negation});
    let both = json!([inside(&pro, false), inside(&chosen, true)]);
    let both = api.dynamic("Other pros", "AND", both).await;
    api.work().await;
    assert_eq!(api.members(&chosen).await, ["ann"]);
    assert_eq!(api.members(&both).await, ["cat", "dan"]);

    // A change reaches the cohorts that use it, and old members are gone.
    let path = format!("cohorts/{pro}");
    let filters = json!({"properties": {"type": "AND", "values": [plan("free")]}});
    api.ok("PATCH", &path, json!({"filters": filters})).await;
    let person = json!({"person_ids": [api.persons["bob"]]});
    let add = format!("cohorts/{chosen}/add_persons_to_static_cohort/");
    api.ok("PATCH", &add, person).await;
    api.work().await;
    assert_eq!(api.members(&pro).await, ["bob", "eve"]);
    assert_eq!(api.members(&both).await, ["eve"]);
    let version = api.get(&path).await["version"].as_i64().unwrap();
    api.ok("POST", &format!("{path}/recalculate"), json!({}))
        .await;
    api.work().await;
    // The same members need no new version.
    assert_eq!(api.get(&path).await["version"], version);
    assert_eq!(api.members(&pro).await, ["bob", "eve"]);

    // No circles, and nothing that is in use disappears.
    let circle = json!({"properties": {"type": "AND", "values": [inside(&both, false)]}});
    let detail = api
        .refused("PATCH", &path, json!({"filters": circle}))
        .await;
    assert!(detail.contains("depends on itself"), "{detail}");
    let detail = api.refused("DELETE", &path, Value::Null).await;
    assert_eq!(detail, "The cohort is used by cohorts 'Other pros'.");
    let used = api.get(&format!("{path}/used_in")).await;
    assert_eq!(used["cohorts"]["results"][0]["id"], both);
    assert_eq!(used["insights"]["total"], 0);
    api.ok("DELETE", &format!("cohorts/{both}"), Value::Null)
        .await;
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(api.get("cohorts/").await["count"], 1);
    api.work().await;

    // The static copy keeps the members.
    api.ok("PATCH", &path, json!({"deleted": false})).await;
    api.work().await;
    let copy = format!("{path}/duplicate_as_static_cohort/");
    let copy = api.ok("POST", &copy, json!({})).await;
    assert_eq!(
        (&copy["name"], &copy["is_static"]),
        (&json!("Pro (static copy)"), &json!(true))
    );
    api.work().await;
    assert_eq!(api.members(&copy["id"]).await, ["bob", "eve"]);

    // Each cohort can name the one before many times, and few of them would fill the memory.
    let many = |id: &Value| json!(vec![inside(id, false); 100]);
    let first = api.dynamic("100 times", "OR", many(&pro)).await;
    let body = json!({"name": "10,000 times",
        "filters": {"properties": {"type": "OR", "values": many(&first)}}});
    let detail = api.refused("POST", "cohorts", body).await;
    assert!(detail.contains("more than 10,000 criteria"), "{detail}");
}

#[tokio::test]
async fn static_members() {
    let api = Api::new().await;
    let upload = async |method: &str, path: &str, name: &str, csv: &str| {
        let part = |name: &str, value: &str| {
            format!("--x\r\ncontent-disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        };
        let body =
            part("name", name) + &part("is_static", "true") + &part("csv", csv) + "--x--\r\n";
        let kind = "multipart/form-data; boundary=x";
        let auth = api.auth();
        api.request(Some(&auth), method, &api.path(path), kind, body)
            .await
    };
    let (status, made) = upload("POST", "cohorts/", "List", "ann\nbob\nbob\nnobody\n").await;
    assert_eq!(status, 201, "{made}");
    assert_eq!(made["last_import_total_count"], 3);
    assert_eq!(made["last_import_unmatched_count"], 1);
    let id = &made["id"];
    api.work().await;
    assert_eq!(api.members(id).await, ["ann", "bob"]);
    // More, by address.
    let path = format!("cohorts/{id}");
    let (status, _) = upload("PATCH", &path, "List", "name,email\nC,cat@example.com\n").await;
    assert_eq!(status, 200);
    let body = json!({"person_id": api.persons["bob"]});
    let remove = format!("{path}/remove_person_from_static_cohort/");
    api.ok("PATCH", &remove, body.clone()).await;
    assert_eq!(api.call("PATCH", &remove, body).await.0, 404);
    api.work().await;
    assert_eq!(api.members(id).await, ["ann", "cat"]);
    assert_eq!(upload("POST", "cohorts/", "List", "a,b\n1,2").await.0, 400);

    // From a query.
    let query = |sql: &str| {
        json!({"name": "Q", "is_static": true, "query":
        {"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": sql}}})
    };
    let sql = "SELECT person_id, count() FROM events WHERE event = 'view' GROUP BY person_id";
    let views = api.ok("POST", "cohorts", query(sql)).await["id"].clone();
    api.work().await;
    assert_eq!(api.members(&views).await, ["bob", "cat"]);
    api.refused("POST", "cohorts", query("SELECT event FROM events"))
        .await;
    api.refused("POST", "cohorts", query("SELECT nothing FROM events"))
        .await;

    // The properties of a page have a limit. Everybody is still listed.
    sqlx::query(
        "UPDATE persons SET properties = properties || jsonb_build_object('long', repeat('x', 5000000))
         WHERE team_id = $1 AND uuid = ANY($2)",
    )
    .bind(api.team.id)
    .bind(vec![api.persons["ann"], api.persons["cat"]])
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let page = api.get(&format!("cohorts/{id}/persons")).await;
    let shown = page["results"].as_array().unwrap();
    let too_large = json!({"$too_large_to_show": true});
    let large = |person: &&Value| person["properties"] == too_large;
    assert_eq!((shown.len(), shown.iter().filter(large).count()), (2, 1));
    assert!(shown[0]["properties"]["long"].is_string());

    // Members belong to one environment.
    let path = format!("/api/projects/{}/cohorts/{id}/persons", api.sibling.id);
    let kind = "application/json";
    let (status, page) = api
        .request(Some(&api.auth()), "GET", &path, kind, String::new())
        .await;
    assert_eq!((status, &page["count"]), (200, &json!(0)));
    // The person of another project with the same distinct id was not taken.
    let strangers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM static_cohort_members WHERE cohort_id = $1 AND team_id <> $2",
    )
    .bind(id.as_i64())
    .bind(api.team.id)
    .fetch_one(&api.context.postgres)
    .await
    .unwrap();
    assert_eq!(strangers, 0);
}

#[tokio::test]
async fn flags_use_cohorts() {
    let api = Api::new().await;
    let pro = api.dynamic("Pro", "AND", json!([plan("pro")])).await;
    let bob = json!([api.persons["bob"]]);
    let list = json!({"name": "List", "is_static": true, "_create_static_person_ids": bob});
    let list = api.ok("POST", "cohorts", list).await["id"].clone();
    for (key, id) in [("pro", &pro), ("list", &list)] {
        let property = json!({"key": "id", "type": "cohort", "operator": "in", "value": id});
        let filters = json!({"groups": [{"properties": [property], "rollout_percentage": 100}]});
        api.ok(
            "POST",
            "feature_flags/",
            json!({"key": key, "filters": filters}),
        )
        .await;
    }
    for (name, in_pro, in_list) in [("ann", true, false), ("bob", false, true)] {
        let body = json!({"token": api.team.api_token, "distinct_id": name}).to_string();
        let (_, answer) = api
            .request(None, "POST", "/flags/?v=2", "application/json", body)
            .await;
        let on = |key: &str| answer["flags"][key]["enabled"].as_bool().unwrap();
        assert_eq!((on("pro"), on("list")), (in_pro, in_list), "{name}");
    }
    // Flags cannot look at events, so the cohort cannot start to.
    let events =
        json!({"properties": {"type": "AND", "values": [did("performed_event", json!({}))]}});
    let path = format!("cohorts/{pro}");
    let detail = api
        .refused("PATCH", &path, json!({"filters": events}))
        .await;
    assert!(
        detail.contains("The feature flag 'pro' uses this cohort"),
        "{detail}"
    );
    let detail = api.refused("DELETE", &path, Value::Null).await;
    assert_eq!(detail, "The cohort is used by feature flags 'pro'.");
}

#[tokio::test]
async fn cohort_endpoints() {
    let api = Api::new().await;
    let filters = json!({"properties": {"type": "AND", "values": [plan("pro")]}});
    let good = json!({"name": " Pro ", "description": "Pays", "filters": filters});
    api.denied("POST", "cohorts", good.clone()).await;
    let made = api.ok("POST", "cohorts/", good.clone()).await;
    assert_eq!((&made["name"], &made["filters"]), (&json!("Pro"), &filters));
    assert_eq!(
        (&made["count"], &made["is_calculating"]),
        (&Value::Null, &json!(true))
    );
    let with = |change: Value| {
        let mut body = good.clone();
        body.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        body
    };
    let only = |criterion: Value| {
        with(json!({"filters": {"properties":
        {"type": "AND", "values": [criterion]}}}))
    };
    for wrong in [
        json!({}),
        json!({"name": "x"}),
        with(json!({"name": " "})),
        with(json!({"filters": {}})),
        with(json!({"filters": {"properties": {"type": "AND", "values": []}}})),
        with(json!({"_create_static_person_ids": [Uuid::nil()]})),
        only(json!({"type": "cohort", "key": "id", "value": MISSING})),
        only(json!({"type": "person", "key": "a", "operator": "regex", "value": "("})),
        only(json!({"type": "person", "key": "a", "operator": "?", "value": "x"})),
        only(did(
            "performed_event",
            json!({"event_type": "actions", "key": MISSING}),
        )),
        only(did("performed_event", json!({"explicit_datetime": "soon"}))),
        json!({"name": "x", "is_static": true, "query": {"kind": "TrendsQuery"}}),
    ] {
        api.refused("POST", "cohorts", wrong).await;
    }
    let path = format!("cohorts/{}", made["id"]);
    for (method, rest) in [
        ("GET", ""),
        ("GET", "/persons"),
        ("GET", "/used_in"),
        ("PATCH", ""),
        ("DELETE", ""),
        ("POST", "/recalculate"),
        ("POST", "/duplicate_as_static_cohort"),
    ] {
        api.denied(method, &format!("{path}{rest}"), json!({"name": "x"}))
            .await;
    }
    api.refused("PATCH", &path, json!({"is_static": true}))
        .await;
    let add = format!("{path}/add_persons_to_static_cohort");
    api.refused("PATCH", &add, json!({"person_ids": [Uuid::nil()]}))
        .await;
    let changed = api.ok("PATCH", &path, json!({"name": "Paying"})).await;
    assert_eq!(
        (&changed["name"], &changed["description"]),
        (&json!("Paying"), &json!("Pays"))
    );
    assert_eq!(api.get("cohorts/?search=payi&limit=5").await["count"], 1);
    assert_eq!(api.get("cohorts/?search=nothing").await["count"], 0);
    assert_eq!(api.get("cohorts/?type=static").await["count"], 0);
    api.refused("GET", "cohorts?type=x", Value::Null).await;

    // Something that worked and then does not is shown, and the members stay.
    let action = json!({"name": "A", "steps": [{"event": "buy"}]});
    let action = api.ok("POST", "actions", action).await["id"].clone();
    let buyers = did(
        "performed_event",
        json!({"event_type": "actions", "key": action}),
    );
    let buyers = api.dynamic("Buyers", "AND", json!([buyers])).await;
    api.work().await;
    assert_eq!(api.members(&buyers).await, ["ann", "bob", "cat", "eve"]);
    api.ok("DELETE", &format!("actions/{action}"), Value::Null)
        .await;
    api.ok("POST", &format!("cohorts/{buyers}/recalculate"), json!({}))
        .await;
    api.work().await;
    // Moved projects can have criteria on what is deleted: nobody did it, and it says so.
    let left = api.get(&format!("cohorts/{buyers}")).await;
    assert_eq!(
        (&left["errors_calculating"], &left["count"]),
        (&json!(0), &json!(0))
    );
    let warning = left["warning"].as_str().unwrap();
    assert!(warning.contains(&format!("action {action}")), "{warning}");
    let change = json!({"name": "Buyers of old", "filters": left["filters"]});
    let renamed = api.ok("PATCH", &format!("cohorts/{buyers}"), change).await;
    // The criteria are the same, so there is nothing to calculate.
    assert_eq!(renamed["is_calculating"], false);
    let again = format!("cohorts/{buyers}/recalculate");
    let asked = api.ok("POST", &again, json!({})).await;
    assert_eq!(asked["is_calculating"], true);
    api.work().await;
    let done = api.get(&format!("cohorts/{buyers}")).await;
    assert_eq!(done["is_calculating"], false);

    let past = api
        .get(&format!("cohorts/{buyers}/calculation_history"))
        .await;
    let counts = past["results"].as_array().unwrap().iter();
    let counts: Vec<_> = counts.map(|row| row["count"].clone()).collect();
    assert_eq!(counts[..2], [json!(0), json!(0)], "{past}");
}

/// A cohort of a moved project can name cohorts that are gone, also turned around.
#[tokio::test]
async fn a_deleted_cohort_has_nobody() {
    let api = Api::new().await;
    let gone = api.dynamic("Gone", "AND", json!([plan("pro")])).await;
    let id = gone.as_i64().unwrap();
    for negated in [false, true] {
        let criterion = json!({
            "type": "cohort", "key": "id", "value": gone, "negation": negated
        });
        let name = format!("Uses it {negated}");
        let user = api
            .dynamic(&name, "OR", json!([criterion, plan("free")]))
            .await;
        sqlx::query("UPDATE cohorts SET deleted_at = now() WHERE id = $1")
            .bind(id)
            .execute(&api.context.postgres)
            .await
            .unwrap();
        api.work().await;
        let left = api.get(&format!("cohorts/{user}")).await;
        let warning = left["warning"].as_str().unwrap();
        assert!(warning.contains(&format!("cohort {gone}")), "{warning}");
        let name = format!("Free {negated}");
        let free = api.dynamic(&name, "OR", json!([plan("free")])).await;
        api.work().await;
        assert_eq!(api.members(&user).await, api.members(&free).await);
        sqlx::query("UPDATE cohorts SET deleted_at = NULL WHERE id = $1")
            .bind(id)
            .execute(&api.context.postgres)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn shows_the_events_that_an_action_would_match() {
    let api = Api::new().await;
    let all = api
        .ok(
            "POST",
            "actions/preview",
            json!({"steps": [{"event": null}]}),
        )
        .await;
    let total = all["count"].as_i64().unwrap();
    assert!(total > 0, "{all}");
    assert_eq!(
        all["results"].as_array().unwrap().len() as i64,
        total.min(10)
    );
    let none = json!({"steps": [{"event": "nobody does this"}]});
    let none = api.ok("POST", "actions/preview", none).await;
    assert_eq!(none, json!({"count": 0, "results": []}));
    // Less far back, and more or fewer rows.
    let last = json!({"steps": [{"event": null}], "hours": 1, "limit": 1});
    let last = api.ok("POST", "actions/preview", last).await;
    assert!(last["count"].as_i64().unwrap() <= total);
    assert!(last["results"].as_array().unwrap().len() <= 1);
    for wrong in [
        json!({"hours": 0}),
        json!({"hours": 169}),
        json!({"limit": 101}),
    ] {
        let mut body = json!({"steps": [{"event": null}]});
        body.as_object_mut()
            .unwrap()
            .extend(wrong.as_object().unwrap().clone());
        api.refused("POST", "actions/preview", body).await;
    }
}

#[tokio::test]
async fn shows_what_uses_an_action() {
    let api = Api::new().await;
    let action = json!({"name": "Buys", "steps": [{"event": "buy"}]});
    let id = api.ok("POST", "actions", action).await["id"].clone();
    let other = json!({"name": "Views", "steps": [{"event": "view"}]});
    let other = api.ok("POST", "actions", other).await["id"].clone();
    let path = format!("actions/{id}/references");
    assert_eq!(api.get(&path).await, json!({"results": []}));
    let series = |actions: &[&Value]| {
        let series = actions.iter();
        let series = series.map(|id| json!({"kind": "ActionsNode", "id": id}));
        json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery",
            "series": series.collect::<Vec<_>>()}})
    };
    // Its id at something else must not count.
    let mixed = json!({"source": {"series": [{"kind": "ActionsNode", "id": other},
        {"kind": "EventsNode", "event": "x", "id": id}]}});
    let sql = |id: &Value| {
        let query = format!("SELECT count() FROM events WHERE matchesAction( {id} )");
        json!({"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": query}})
    };
    let retention = json!({"source": {"retentionFilter":
        {"returningEntity": {"type": "actions", "id": id.to_string()}}}});
    for (name, query) in [
        ("Series", series(&[&other, &id])),
        ("Other series", series(&[&other])),
        ("Mixed", mixed),
        ("SQL", sql(&id)),
        (
            "Other SQL",
            sql(&json!(format!("{id}0").parse::<i64>().unwrap())),
        ),
        ("Retention", retention),
    ] {
        sqlx::query(
            "INSERT INTO insights (team_id, short_id, name, query) VALUES ($1, $2, $2, $3)",
        )
        .bind(api.team.id)
        .bind(name)
        .bind(query)
        .execute(&api.context.postgres)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO destinations (team_id, name, template_id, filters)
         VALUES ($1, 'Hook', 'webhook', $2), ($1, 'All', 'webhook', '{}')",
    )
    .bind(api.team.id)
    .bind(json!({"actions": [{"id": id, "type": "actions"}]}))
    .execute(&api.context.postgres)
    .await
    .unwrap();
    sqlx::query("INSERT INTO surveys (id, team_id, name, conditions) VALUES ($1, $2, 'Asks', $3)")
        .bind(Uuid::new_v4())
        .bind(api.team.id)
        .bind(json!({"actions": {"values": [{"id": id}]}}))
        .execute(&api.context.postgres)
        .await
        .unwrap();
    let buyers = did(
        "performed_event",
        json!({"event_type": "actions", "key": id}),
    );
    api.dynamic("Buyers", "AND", json!([buyers])).await;
    let found = api.get(&path).await;
    let found = found["results"].as_array().unwrap().iter();
    let mut found: Vec<String> = found
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap().to_owned();
            format!("{} {}", text("type"), text("name"))
        })
        .collect();
    found.sort();
    let expected = [
        "cohort Buyers",
        "destination Hook",
        "insight Retention",
        "insight SQL",
        "insight Series",
        "survey Asks",
    ];
    assert_eq!(found, expected);
    api.denied("GET", &path, Value::Null).await;
}

/// PostHog calls it a one-time snapshot.
#[tokio::test]
async fn static_cohorts_can_come_from_criteria() {
    let api = Api::new().await;
    let filters = json!({"properties": {"type": "OR", "values": [
        {"type": "AND", "values": [plan("pro")]}]}});
    let body = json!({"name": "Pro then", "is_static": true, "filters": filters});
    let made = api.ok("POST", "cohorts", body.clone()).await;
    assert_eq!(
        (
            &made["is_static"],
            &made["filters"],
            &made["is_calculating"]
        ),
        (&json!(true), &filters, &json!(true))
    );
    api.work().await;
    let id = &made["id"];
    let members = api.members(id).await;
    let dynamic = api.dynamic("Pro now", "AND", json!([plan("pro")])).await;
    api.work().await;
    assert_eq!(members, api.members(&dynamic).await);
    assert!(!members.is_empty());

    // Who is taken out stays out: the criteria are not used again.
    let gone = api.persons[members[0]];
    let path = format!("cohorts/{id}/remove_person_from_static_cohort");
    api.ok("PATCH", &path, json!({"person_id": gone})).await;
    api.ok("POST", &format!("cohorts/{id}/recalculate"), json!({}))
        .await;
    api.work().await;
    assert_eq!(api.members(id).await, members[1..]);

    let mut wrong = body.clone();
    wrong["filters"] = json!({"properties": {"type": "AND", "values": [
        {"type": "cohort", "key": "id", "value": MISSING}]}});
    api.refused("POST", "cohorts", wrong).await;
    // A list wins, and empty groups count as nothing.
    for filters in [
        filters.clone(),
        json!({"properties": {"type": "OR", "values": [{"type": "OR", "values": []}]}}),
    ] {
        let list = json!({"name": "List", "is_static": true, "filters": filters,
            "_create_static_person_ids": [api.persons["bob"]]});
        let list = api.ok("POST", "cohorts", list).await;
        api.work().await;
        assert_eq!(api.members(&list["id"]).await, ["bob"]);
        assert_eq!(list["filters"], json!({}));
    }

    // Which of some persons are in it.
    let all = members.iter().map(|name| api.persons[name].to_string());
    let all: Vec<_> = all.collect();
    let path = format!("cohorts/{id}/persons?person_ids={}", all.join(","));
    assert_eq!(api.get(&path).await["count"], members.len() - 1);
    api.refused(
        "GET",
        &format!("cohorts/{id}/persons?person_ids=x"),
        Value::Null,
    )
    .await;
    let path = format!("cohorts/{dynamic}/persons?person_ids={}", all[0]);
    api.refused("GET", &path, Value::Null).await;
}

#[tokio::test]
async fn experiments_keep_a_cohort() {
    let api = Api::new().await;
    let pro = api.dynamic("Pro", "AND", json!([plan("pro")])).await;
    let flag = json!({"key": "exp", "filters": {"groups": [
        {"properties": [], "rollout_percentage": 100}]}});
    let flag = api.ok("POST", "feature_flags/", flag).await["id"].clone();
    let property = json!({"key": "id", "type": "cohort", "operator": "in", "value": pro});
    let metrics = json!([{"source": {"kind": "EventsNode", "event": "buy",
        "properties": [property]}}]);
    sqlx::query(
        "INSERT INTO experiments (team_id, feature_flag_id, name, metrics)
         VALUES ($1, $2, 'Price', $3)",
    )
    .bind(api.team.id)
    .bind(flag.as_i64())
    .bind(metrics)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let used = api.get(&format!("cohorts/{pro}/used_in")).await;
    assert_eq!(
        (
            &used["experiments"]["total"],
            &used["experiments"]["results"][0]["name"]
        ),
        (&json!(1), &json!("Price"))
    );
    let detail = api
        .refused("DELETE", &format!("cohorts/{pro}"), Value::Null)
        .await;
    assert_eq!(detail, "The cohort is used by experiments 'Price'.");
}

#[tokio::test]
async fn old_cohorts_are_calculated_again() {
    let api = Api::new().await;
    let pro = api.dynamic("Pro", "AND", json!([plan("pro")])).await;
    api.work().await;
    let schedule = app_cohorts::jobs();
    let schedule = schedule.iter().find(|job| job.every().is_some()).unwrap();
    // Other tests have cohorts too.
    let is_due = async || {
        api.jobs.0.lock().unwrap().clear();
        let stop = CancellationToken::new();
        schedule.run(&api.context, json!({}), stop).await.unwrap();
        let jobs = api.jobs.0.lock().unwrap();
        jobs.iter()
            .any(|job| job.payload["cohort"] == pro && job.payload["team"] == api.team.id.0)
    };
    assert!(!is_due().await);
    // The oldest of all, so that it is among the first.
    sqlx::query(
        "UPDATE cohort_calculations SET calculated_at = '2000-01-01', started_at = NULL
         WHERE cohort_id = $1",
    )
    .bind(pro.as_i64())
    .execute(&api.context.postgres)
    .await
    .unwrap();
    assert!(is_due().await);
}

#[tokio::test]
async fn actions() {
    let api = Api::new().await;
    let steps = json!([{"event": "$autocapture", "selector": "a.buy > span", "text": "Buy",
        "text_matching": "contains"}, {"event": "$pageview", "url": "/pay",
        "properties": [{"key": "$browser", "value": "Chrome", "type": "event"}]}]);
    let new = json!({"name": " Buys ", "steps": steps, "tags": ["B", "a"]});
    api.denied("POST", "actions", new.clone()).await;
    let action = api.ok("POST", "actions/", new.clone()).await;
    assert_eq!(
        (&action["name"], &action["tags"]),
        (&json!("Buys"), &json!(["a", "b"]))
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
        api.refused("POST", "actions", wrong).await;
    }
    let path = format!("actions/{}", action["id"]);
    let pin = json!({"pinned_at": "2026-01-01T00:00:00Z", "description": "All buys"});
    api.ok("PATCH", &path, pin).await;
    let copy = api
        .ok("POST", &format!("{path}/duplicate"), Value::Null)
        .await;
    assert_eq!(
        (&copy["name"], &copy["pinned_at"]),
        (&json!("Buys (copy)"), &Value::Null)
    );
    let names = |page: Value| -> Vec<Value> {
        let results = page["results"].as_array().unwrap().iter();
        results.map(|row| row["name"].clone()).collect()
    };
    let found = names(api.get("actions?search=buys&limit=10").await);
    assert_eq!(found, ["Buys", "Buys (copy)"]);
    api.denied("DELETE", &path, Value::Null).await;
    api.denied("GET", &path, Value::Null).await;
    api.ok("DELETE", &path, Value::Null).await;
    assert_eq!(names(api.get("actions/").await), ["Buys (copy)"]);
    let back = api.ok("PATCH", &path, json!({"deleted": false})).await;
    assert_eq!(
        (&back["deleted"], &back["description"]),
        (&json!(false), &json!("All buys"))
    );
}

/// With the queries that the web app sends for a click on a value.
#[tokio::test]
async fn persons_behind_a_number() {
    let api = Api::new().await;
    let dan = api.persons["dan"];
    api.event(&api.team, dan, "open", 2.004, 0).await;
    api.event(&api.team, dan, "close", 2.0, 0).await;
    let node = |event: &str| json!({"kind": "EventsNode", "event": event});
    let point = |source: Value, place: Value| {
        let mut point = json!({"kind": "InsightActorsQuery", "source": source});
        let all = point.as_object_mut().unwrap();
        all.extend(place.as_object().unwrap().clone());
        point
    };
    let range = |from: &str| json!({"date_from": from});
    let day = |ago: i64| {
        let day = Utc::now() - Duration::days(ago);
        day.format("%Y-%m-%d").to_string()
    };
    let trends = json!({"kind": "TrendsQuery", "series": [node("buy")], "dateRange": range("-7d")});
    let mut total = trends.clone();
    total["trendsFilter"] = json!({"display": "BoldNumber"});
    let funnel = |step: i64| {
        let source = json!({"kind": "FunnelsQuery", "series": [node("view"), node("buy")],
            "dateRange": range("-30d")});
        json!({"kind": "FunnelsActorsQuery", "source": source, "funnelStep": step})
    };
    let entity = json!({"id": "view", "type": "events"});
    let retention = json!({"kind": "RetentionQuery", "retentionFilter": {"period": "Day",
        "totalIntervals": 8, "targetEntity": entity, "returningEntity": entity}});
    let lifecycle = json!({"kind": "LifecycleQuery", "series": [node("buy")], "interval": "day",
        "dateRange": range("-7d")});
    let stickiness = json!({"kind": "StickinessQuery", "series": [node("buy")], "interval": "day",
        "dateRange": range("-7d")});
    let paths = json!({"kind": "PathsQuery", "dateRange": range("-30d"), "pathsFilter":
        {"includeEventTypes": ["custom_event"], "pathStartKey": "1_open", "pathEndKey": "2_close"}});
    let first = json!({"day": day(1), "series": 0});
    let returned = json!({"day": day(1), "status": "resurrecting", "series": 0});
    let mut made = vec![];
    for (name, source, expected) in [
        ("a day of trends", point(trends, first), vec!["ann", "cat"]),
        (
            "a total of trends",
            point(total, json!({"series": 0})),
            vec!["ann", "cat", "eve"],
        ),
        ("reached a step", funnel(2), vec!["cat"]),
        ("lost before it", funnel(-2), vec!["bob"]),
        (
            "retention",
            point(retention, json!({"interval": 5})),
            vec!["cat"],
        ),
        ("lifecycle", point(lifecycle, returned), vec!["ann", "cat"]),
        (
            "stickiness",
            point(stickiness, json!({"day": 2, "series": 0})),
            vec!["ann"],
        ),
        ("paths", point(paths, json!({})), vec!["dan"]),
    ] {
        made.push((name, api.behind(name, source).await, expected));
    }
    let source = json!({"kind": "TrendsQuery", "dateRange": range("-7d"), "series":
        [{"kind": "EventsNode", "event": "buy", "math": "unique_group", "math_group_type_index": 0}]});
    let groups = point(source, json!({"day": day(1), "series": 0}));
    let groups = api.behind("groups", groups).await;
    api.work().await;
    for (name, id, expected) in made {
        assert_eq!(api.members(&id).await, expected, "{name}");
    }
    let groups = api.get(&format!("cohorts/{groups}")).await;
    let detail = groups["last_error_message"].as_str().unwrap();
    assert!(detail.contains("not persons"), "{detail}");
}

/// The persons behind a tile are those with the filters of its dashboard.
#[tokio::test]
async fn persons_behind_a_tile_of_a_dashboard() {
    let api = Api::new().await;
    let trends = json!({"kind": "TrendsQuery", "dateRange": {"date_from": "-7d"},
        "trendsFilter": {"display": "BoldNumber"},
        "series": [{"kind": "EventsNode", "event": "buy"}]});
    let source = json!({"kind": "InsightActorsQuery", "source": trends, "series": 0});
    let query = json!({"kind": "ActorsQuery", "select": ["actor"], "source": source});
    let pro = json!([{"key": "plan", "type": "person", "operator": "exact", "value": ["pro"]}]);
    let mut made = Vec::new();
    for (name, filters, expected) in [
        ("none", Value::Null, vec!["ann", "cat", "eve"]),
        ("pro", json!({"properties": pro}), vec!["ann", "cat"]),
        (
            "more time",
            json!({"date_from": "-30d"}),
            vec!["ann", "bob", "cat", "eve"],
        ),
    ] {
        let body = json!({"name": name, "is_static": true, "query": query,
            "filters_override": filters});
        let id = api.ok("POST", "cohorts/", body).await["id"].clone();
        made.push((name, id, expected));
    }
    api.work().await;
    for (name, id, expected) in made {
        assert_eq!(api.members(&id).await, expected, "{name}");
    }
    let sql = json!({"kind": "HogQLQuery", "query": "SELECT person_id FROM events"});
    for query in [sql, Value::Null] {
        let body = json!({"name": "x", "is_static": true, "query": query,
            "filters_override": {"date_from": "-7d"}});
        api.refused("POST", "cohorts/", body).await;
    }
}

/// The persons of a query join those who are in a static cohort already, whose own query stays.
#[tokio::test]
async fn a_query_adds_to_a_static_cohort() {
    let api = Api::new().await;
    let buyers = |days: &str| {
        let trends = json!({"kind": "TrendsQuery", "dateRange": {"date_from": days},
            "trendsFilter": {"display": "BoldNumber"},
            "series": [{"kind": "EventsNode", "event": "buy"}]});
        let source = json!({"kind": "InsightActorsQuery", "source": trends, "series": 0});
        json!({"kind": "ActorsQuery", "select": ["actor"], "source": source})
    };
    let pro = json!({"properties":
        [{"key": "plan", "type": "person", "operator": "exact", "value": ["pro"]}]});
    let body = json!({"name": "list", "is_static": true, "query": buyers("-7d"),
        "filters_override": pro});
    let made = api.ok("POST", "cohorts/", body).await;
    let id = made["id"].clone();
    let path = format!("cohorts/{id}/");
    api.work().await;
    assert_eq!(api.members(&id).await, ["ann", "cat"]);

    // The stored query, sent back with a new name, adds nobody again.
    let body = json!({"name": "a list", "query": made["query"]});
    let same = api.ok("PATCH", &path, body).await;
    assert_eq!(same["is_calculating"], false);

    // Two at once are both done.
    let first = api
        .ok("PATCH", &path, json!({"query": buyers("-7d")}))
        .await;
    assert_eq!(first["is_calculating"], true);
    let sql = "SELECT person_id FROM events WHERE event = 'buy'";
    let sql = json!({"kind": "HogQLQuery", "query": sql});
    let second = api.ok("PATCH", &path, json!({"query": sql})).await;
    assert_eq!(second["query"], made["query"]);
    api.work().await;
    assert_eq!(api.members(&id).await, ["ann", "bob", "cat", "eve"]);

    let wrong = json!({"query": {"kind": "HogQLQuery", "query": "SELECT 1 AS one"}});
    api.refused("PATCH", &path, wrong).await;
    let filters = json!({"properties": {"type": "AND", "values":
        [{"type": "person", "key": "plan", "operator": "exact", "value": ["pro"]}]}});
    let dynamic = json!({"name": "dynamic", "filters": filters});
    let dynamic = api.ok("POST", "cohorts/", dynamic).await["id"].clone();
    let body = json!({"query": buyers("-7d")});
    api.refused("PATCH", &format!("cohorts/{dynamic}/"), body)
        .await;
}

/// Pages of the query end at 10,000 persons, but a cohort has all of them.
#[tokio::test]
async fn many_persons_behind_a_number() {
    let api = Api::new().await;
    let insert = api.context.clickhouse.statement(
        "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, person_id, person_mode, version, properties) \
         SELECT {team:Int64}, generateUUIDv4(), 'crowd', toString(number), now(), now(), \
             toUUID(concat('00000000-0000-4000-8000-', leftPad(toString(number), 12, '0'))), 'full', 1, '{}' FROM numbers(12000)",
    );
    insert.param("team", api.team.id).execute().await.unwrap();
    let series = json!([{"kind": "EventsNode", "event": "crowd"}]);
    let trends = json!({"kind": "TrendsQuery", "series": series, "dateRange": {"date_from": "-1d"},
        "trendsFilter": {"display": "BoldNumber"}});
    let source = json!({"kind": "InsightActorsQuery", "source": trends, "series": 0});
    let actors = json!({"kind": "ActorsQuery", "source": source});
    let sql = "SELECT person_id, distinct_id FROM events WHERE event = 'crowd'";
    for query in [actors, json!({"kind": "HogQLQuery", "query": sql})] {
        let people = api.context.query.people(api.team.id, &query).await.unwrap();
        assert_eq!((people.ids.len(), people.are_distinct_ids), (12_000, false));
    }
}

/// Postgres holds numbers and depths that serde does not. Copied data and SQL can bring them.
#[tokio::test]
async fn extreme_json_only_stops_its_own_cohort() {
    let api = Api::new().await;
    let project = api.team.project_id;
    let store = async |id: &Value, filters: String| {
        sqlx::query("UPDATE cohorts SET filters = $2::jsonb WHERE id = $1")
            .bind(id.as_i64())
            .bind(filters)
            .execute(&api.context.postgres)
            .await
            .unwrap();
    };
    let again = async |id: &Value| {
        let path = format!("cohorts/{id}/recalculate");
        api.ok("POST", &path, json!({})).await;
        api.work().await;
        api.get(&format!("cohorts/{id}")).await
    };
    let good = api.dynamic("Good", "AND", json!([plan("pro")])).await;
    let extreme = api.dynamic("Extreme", "AND", json!([plan("pro")])).await;
    let deep = api.dynamic("Deep", "AND", json!([plan("pro")])).await;
    let uses = json!([{"type": "cohort", "key": "id", "value": deep}]);
    let uses = api.dynamic("Uses deep", "AND", uses).await;
    api.work().await;
    let everybody_pro = ["ann", "cat", "dan"];
    assert_eq!(api.members(&deep).await, everybody_pro);

    let levels = "[".repeat(200) + &"]".repeat(200);
    store(&deep, format!(r#"{{"properties": {levels}}}"#)).await;
    sqlx::query(
        "INSERT INTO actions (project_id, name, steps) VALUES
             ($1, 'Huge', '[{\"event\": \"buy\", \"x\": 1e400}]'), ($1, 'Deep', $2::jsonb)",
    )
    .bind(project)
    .bind(&levels)
    .execute(&api.context.postgres)
    .await
    .unwrap();

    // Properties as large as they can be. Larger numbers are null once they are stored.
    let rich = json!({"plan": "rich", "score": f64::MAX, "low": f64::MIN, "id": u64::MAX});
    let id = Uuid::new_v4();
    let row = json!({"team_id": api.team.id, "id": id, "properties": rich.to_string(),
        "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0});
    api.insert("persons", row).await;
    let odd = Uuid::new_v4();
    let row = json!({"team_id": api.team.id, "id": odd,
        "properties": r#"{"plan":"odd","score":1e400}"#, "is_identified": true,
        "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0});
    api.insert("persons", row).await;
    let time = (Utc::now() - Duration::days(1)).format("%Y-%m-%d %H:%M:%S");
    for (person, amount) in [(id, "1.7e308"), (odd, "-1e999")] {
        let row = json!({"team_id": api.team.id, "uuid": Uuid::new_v4(), "event": "pay",
            "distinct_id": "x", "timestamp": time.to_string(), "created_at": time.to_string(),
            "person_id": person, "person_mode": "full", "version": 1,
            "properties": format!(r#"{{"amount":{amount}}}"#)});
        api.insert("events", row).await;
    }

    sqlx::query(
        "INSERT INTO property_definitions (project_id, type, name, property_type)
         VALUES ($1, 2, 'score', 'Numeric'), ($1, 1, 'amount', 'Numeric')",
    )
    .bind(project)
    .execute(&api.context.postgres)
    .await
    .unwrap();
    let score = |operator: &str, value: &str| {
        format!(
            r#"{{"type": "person", "key": "score", "operator": "{operator}", "value": {value}}}"#
        )
    };
    let paid = |operator: &str, value: &str| {
        format!(
            r#"{{"type": "behavioral", "value": "performed_event", "event_type": "events",
                "key": "pay", "time_value": 30, "time_interval": "day", "event_filters": [
                {{"type": "event", "key": "amount", "operator": "{operator}", "value": {value}}}]}}"#
        )
    };
    let only = |criterion: String| {
        format!(r#"{{"properties": {{"type": "AND", "values": [{criterion}]}}}}"#)
    };
    // The largest numbers work.
    for (criterion, count) in [
        (score("gt", "1e308"), 1),
        (score("lt", "1.7976931348623157e308"), 0),
        (score("lte", "1.7976931348623157e308"), 1),
        (paid("gt", "1.6e308"), 1),
        (paid("lt", "-1.7e308"), 0),
    ] {
        store(&extreme, only(criterion.clone())).await;
        let shown = again(&extreme).await;
        assert_eq!(shown["last_error_message"], Value::Null, "{criterion}");
        assert_eq!(shown["count"], count, "{criterion}");
    }
    // Larger ones are an error of this cohort, as at PostHog, and nobody comes or goes.
    store(&extreme, only(plan("pro").to_string())).await;
    assert_eq!(again(&extreme).await["count"], 3);
    let nines = "9".repeat(401);
    for criterion in [
        score("lt", "1e400"),
        score("gt", "-1e400"),
        score("exact", "[1e400, 5]"),
        paid("lt", &nines),
    ] {
        store(&extreme, only(criterion.clone())).await;
        let shown = again(&extreme).await;
        let error = shown["last_error_message"].as_str().unwrap();
        assert!(error.contains("too large"), "{criterion}: {error}");
        assert_eq!(shown["count"], 3, "{criterion}");
        assert_eq!(api.kept(&extreme).await, everybody_pro);
        // Saving what the page shows must not make it work.
        let path = format!("cohorts/{extreme}");
        let renamed = json!({"name": "Extreme 2", "filters": shown["filters"]});
        api.ok("PATCH", &path, renamed).await;
        assert!(again(&extreme).await["last_error_message"].is_string());
        let mut changed = shown["filters"].clone();
        changed["properties"]["type"] = json!("OR");
        let refused = api
            .refused("PATCH", &path, json!({"filters": changed}))
            .await;
        assert!(refused.contains("too large"), "{refused}");
    }

    // Only the ones that need it fail. They keep their members.
    for id in [&deep, &uses] {
        let shown = again(id).await;
        let error = shown["last_error_message"].as_str().unwrap();
        assert!(error.contains("nested too deeply"), "{error}");
        assert_eq!(shown["errors_calculating"], 1);
        assert_eq!(shown["count"], 3);
        assert_eq!(api.kept(id).await, everybody_pro);
    }
    let fine = again(&good).await;
    assert_eq!(fine["last_error_message"], Value::Null);
    assert_eq!(api.members(&good).await, everybody_pro);
    assert_eq!(api.get("cohorts").await["count"], 4);
    assert_eq!(api.get("actions").await["count"], 2);
    // Every query of the project needs the actions.
    let any = json!({"steps": [{"event": "buy"}]});
    assert!(api.ok("POST", "actions/preview", any).await["count"].as_i64() > Some(0));

    let postgres = &api.context.postgres;
    sqlx::query("INSERT INTO feature_flags (team_id, key, filters) VALUES ($1, 'needs', $2)")
        .bind(api.team.id)
        .bind(json!({"groups": [{"properties": [{"type": "cohort", "key": "id", "value": uses}]}]}))
        .execute(postgres)
        .await
        .unwrap();
    let persons = &*api.context.persons;
    let found = app_cohorts::health::broken(postgres, persons, api.team.id).await;
    let found: Vec<_> = { found.unwrap().into_iter() }
        .map(|cohort| (json!(cohort.id), cohort.flags, cohort.was_broken))
        .collect();
    let needs = vec!["needs".to_owned()];
    assert_eq!(
        found,
        [
            (extreme, vec![], true),
            (deep, needs.clone(), false),
            (uses, needs, false)
        ]
    );
}
