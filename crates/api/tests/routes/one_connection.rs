//! Whoever holds a connection, as in a transaction, must not wait for another one: with as many
//! such requests as there are connections, all of them would wait for each other. With a pool
//! of a single one, that shows with the first.

use std::time::{Duration, Instant};

use app_api::accounts::Accounts;
use std::sync::Arc;
use tower::ServiceExt as _;

use super::bad_input::{LEFT_OUT, Tester, fields, full_body, use_databases};
use super::*;

/// For a connection.
const WAIT: Duration = Duration::from_secs(3);

/// The same server with a pool of one.
fn with_one_connection(server: &Server) -> Server {
    let mut context = server.context.clone();
    let options = (*context.postgres.connect_options()).clone();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(WAIT)
        .connect_lazy_with(options);
    context.postgres = pool.clone();
    let accounts = Accounts::new(pool.clone(), &context.config, context.secrets.clone());
    let accounts = accounts.unwrap().with_clock(server.clock.clone());
    let accounts = Arc::new(accounts.with_mailer(server.mails.clone()));
    context.auth = accounts.clone();
    context.teams = accounts.clone();
    let mut one = Server {
        context,
        accounts,
        pool,
        router: axum::Router::new(),
        mails: server.mails.clone(),
        clock: server.clock.clone(),
    };
    use_databases(&mut one);
    one
}

fn request(who: &As, method: &str, path: &str, body: &Value) -> Request<Body> {
    let text = match body {
        Value::Null => String::new(),
        body => body.to_string(),
    };
    let mut request = Request::builder().method(method).uri(path);
    if !body.is_null() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let mut request = request.body(Body::from(text)).unwrap();
    request.headers_mut().extend(who.headers());
    request
}

/// Every route with a good request, and with each field that can be left out.
async fn part(part: usize) {
    let mut world = world().await;
    use_databases(&mut world.server);
    let all = routes().into_iter().chain(hidden()).enumerate();
    let all = all.filter(|(at, _)| at % 3 == part).map(|(_, mut route)| {
        route.body = full_body(&route.name).unwrap_or(route.body);
        route
    });
    let tester = Tester::new(world, all.collect());
    let one = with_one_connection(&tester.world.server);
    let (mut faults, mut count) = (Vec::new(), 0);
    for route in &tester.routes {
        if LEFT_OUT.contains(&route.name.as_str()) {
            continue;
        }
        let thing = tester.thing(route).await;
        // The project and its people are needed until the end.
        if route.method == "DELETE" && thing.is_none() {
            continue;
        }
        let thing = thing.as_ref().map(|(title, id)| (&**title, &**id));
        let path = tester.world.path(route, &tester.world.ids, thing);
        let mut bodies = vec![(String::new(), route.body.clone())];
        let method = route.method.to_lowercase();
        let schema = &tester.doc["paths"][&route.path][&method]["requestBody"]["content"]["application/json"]
            ["schema"];
        if route.body.is_object() {
            for (name, value) in fields(&tester.doc, schema) {
                if route.body.get(&name).is_none() {
                    let mut body = route.body.clone();
                    body[&name] = value;
                    bodies.push((name, body));
                }
            }
        }
        for (field, body) in bodies {
            count += 1;
            let ask = || request(&tester.world.owner, &route.method, &path, &body);
            let start = Instant::now();
            // What is in the answer does not matter, and some never end.
            let status = one.router.clone().oneshot(ask()).await.unwrap().status();
            let is_slow = start.elapsed() >= WAIT;
            if !(is_slow || status == 500 || status == 503) {
                continue;
            }
            // Some need what is not there in a test, however many connections there are.
            let start = Instant::now();
            let router = tester.world.server.router.clone();
            let other = router.oneshot(ask()).await.unwrap().status();
            if other != status || (is_slow && start.elapsed() < WAIT) {
                let name = &route.name;
                faults.push(format!("{name} with `{field}`: {status}, and not {other}"));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    assert!(count > 300, "{count}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_connection_is_enough_1() {
    part(0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_connection_is_enough_2() {
    part(1).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_connection_is_enough_3() {
    part(2).await;
}

/// Those that once took a second connection in their transaction.
#[tokio::test(flavor = "multi_thread")]
async fn many_changes_at_once_share_one_connection() {
    let mut world = world().await;
    use_databases(&mut world.server);
    let one = with_one_connection(&world.server);
    let project = format!("/api/projects/{}", world.ids["team_id"]);
    let send = async |server: &Server, method: &str, path: &str, body: &Value| {
        let path = format!("{project}{path}");
        server
            .send(request(&world.owner, method, &path, body))
            .await
    };
    let make = async |path: &str, body: Value| {
        let reply = send(&world.server, "POST", path, &body).await;
        assert!(
            reply.status.is_success(),
            "{path}: {} {}",
            reply.status,
            reply.body
        );
        reply.body
    };
    let me = request(&world.owner, "GET", "/api/users/@me/", &Value::Null);
    let me = world.server.send(me).await.expect(200).body["id"].clone();
    let trends = json!({ "kind": "InsightVizNode", "source": { "kind": "TrendsQuery",
        "series": [{ "kind": "EventsNode", "event": "x" }] } });
    let insight =
        async || make("/insights/", json!({ "name": "x", "query": trends })).await["id"].clone();
    let (first, second) = (insight().await, insight().await);
    let mut alert = full_body("POST /api/projects/{project_id}/alerts/").unwrap();
    alert["insight"] = first.clone();
    alert["subscribed_users"] = json!([]);
    let alert = make("/alerts/", alert).await["id"].clone();
    let mut report = full_body("POST /api/projects/{project_id}/subscriptions/").unwrap();
    report["insight"] = first.clone();
    let report = make("/subscriptions/", report).await["id"].clone();
    let export = make(
        "/batch_exports",
        json!({ "name": "x", "interval": "hour", "format": "jsonl",
        "bucket": "b", "access_key_id": "k", "secret_access_key": "s" }),
    );
    let export = export.await["id"].clone();
    let pro = |value: usize| {
        json!({ "key": "plan", "value": [value.to_string()], "operator": "exact",
        "type": "person" })
    };
    let group = |value: usize| {
        json!({ "properties": { "type": "OR", "values": [
        { "type": "AND", "values": [pro(value)] }] } })
    };
    let cohort = make("/cohorts", json!({ "name": "x", "filters": group(0) })).await["id"].clone();
    let everybody = json!({ "groups": [{ "properties": [], "rollout_percentage": 100 }] });
    let flag = make(
        "/feature_flags",
        json!({ "key": "x", "filters": everybody }),
    )
    .await["id"]
        .clone();
    let active = |value: bool| json!({ "operation": "update_status", "value": value });
    let later = make(
        "/scheduled_changes",
        json!({ "model_name": "FeatureFlag",
        "record_id": flag.to_string(), "scheduled_at": "2099-01-01T00:00:00Z",
        "payload": active(true) }),
    );
    let later = later.await["id"].clone();
    let text = |id: &Value| id.as_str().map_or(id.to_string(), str::to_owned);

    let change = |number: usize| {
        let insight = if number.is_multiple_of(2) {
            &first
        } else {
            &second
        };
        [
            (
                "PATCH",
                format!("/alerts/{}/", text(&alert)),
                json!({ "insight": insight, "subscribed_users": [me] }),
            ),
            (
                "PATCH",
                format!("/subscriptions/{}/", text(&report)),
                json!({ "insight": insight }),
            ),
            (
                "PATCH",
                format!("/batch_exports/{}", text(&export)),
                json!({ "filters": [pro(number)] }),
            ),
            (
                "PATCH",
                format!("/cohorts/{}", text(&cohort)),
                json!({ "filters": group(number) }),
            ),
            (
                "PATCH",
                format!("/scheduled_changes/{}", text(&later)),
                json!({ "payload": active(number.is_multiple_of(2)) }),
            ),
            (
                "POST",
                "/error_tracking/issues/bulk".to_owned(),
                json!({ "ids": [Uuid::nil()], "action": "assign", "assignee": { "type": "user", "id": me } }),
            ),
        ]
    };
    let changes: Vec<_> = (0..8).flat_map(change).collect();
    let work = changes.iter().map(async |(method, path, body)| {
        let reply = send(&one, method, path, body).await;
        assert_eq!(reply.status, 200, "{method} {path}: {}", reply.body);
    });
    futures::future::join_all(work).await;
}
