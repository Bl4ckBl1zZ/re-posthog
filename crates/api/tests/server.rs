//! The whole server on a real socket: sign up, send events, and find them again.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use app_core::config::Config;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

fn config(data: &std::path::Path, url: &str) -> Config {
    Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.into()),
        "DATA_DIR" => Some(data.to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" => Some("true".into()),
        _ => std::env::var(name).ok(),
    })
    .unwrap()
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
async fn events_go_in_and_come_out() {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}");
    let stop = CancellationToken::new();
    let config = config(data.path(), &url);
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    let http = Client::new();

    until("ready", async || {
        let answer = http.get(format!("{url}/_ready")).send().await.ok()?;
        answer.status().is_success().then_some(())
    })
    .await;

    // A person signs up and gets a project.
    let person = uuid::Uuid::new_v4().simple().to_string();
    let answer = http
        .post(format!("{url}/api/signup/"))
        .header("origin", &url)
        .json(&json!({
            "email": format!("{person}@example.com"),
            "password": "correct horse battery staple 42",
            "organization_name": "Test",
        }))
        .send()
        .await
        .unwrap();
    let status = answer.status();
    let cookies: Vec<_> = answer
        .headers()
        .get_all("set-cookie")
        .iter()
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
    let cookie = cookies.join("; ");
    assert_eq!(status, 201, "{}", answer.text().await.unwrap());
    let get = async |path: &str| -> Value {
        let request = http.get(format!("{url}{path}")).header("cookie", &cookie);
        let answer = request.send().await.unwrap();
        assert_eq!(answer.status(), 200, "{path}");
        answer.json().await.unwrap()
    };
    let project = get("/api/projects/").await["results"][0].clone();
    let (team, token) = (&project["id"], project["api_token"].as_str().unwrap());

    // The SDK sends events, one of them as the page is closed.
    let event = |name: &str| {
        json!({"event": name, "distinct_id": person, "uuid": uuid::Uuid::now_v7(),
            "properties": {"$browser": "Firefox", "$set": {"plan": "pro"}}})
    };
    let batch = json!({"api_key": token, "batch": [event("opened"), event("clicked")]});
    let request = http.post(format!("{url}/batch/")).json(&batch);
    assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);

    let beacon = json!({"api_key": token, "batch": [event("closed")]}).to_string();
    let mut socket = TcpStream::connect(address).await.unwrap();
    let head = format!(
        "POST /batch/ HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\n\
         content-length: {}\r\n\r\n",
        beacon.len()
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(beacon.as_bytes()).await.unwrap();
    socket.shutdown().await.unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");

    // They can be queried, with the properties of the person.
    let sql =
        "SELECT event, person.properties.plan, properties.$browser FROM events ORDER BY event";
    let results = until("events", async || {
        let answer = http
            .post(format!("{url}/api/environments/{team}/query/"))
            .header("cookie", &cookie)
            .header("origin", &url)
            .json(&json!({"query": {"kind": "HogQLQuery", "query": sql}, "refresh": "force_blocking"}))
            .send()
            .await
            .unwrap();
        let status = answer.status();
        let body: Value = answer.json().await.unwrap();
        assert_eq!(status, 200, "{body}");
        // Properties of persons arrive up to two seconds after the events.
        let rows = body["results"].as_array().unwrap();
        (rows.len() == 3 && rows.iter().all(|row| !row[1].is_null()))
            .then(|| body["results"].clone())
    })
    .await;
    let row = |event: &str| json!([event, "pro", "Firefox"]);
    assert_eq!(
        results,
        json!([row("clicked"), row("closed"), row("opened")])
    );

    // The person is there, and the page is served with its policy.
    let persons = get(&format!("/api/projects/{team}/persons/")).await;
    assert_eq!(persons["results"][0]["properties"]["plan"], "pro");
    let page = http.get(&url).header("accept", "text/html").send().await;
    assert!(
        page.unwrap()
            .headers()
            .contains_key("content-security-policy")
    );

    // Without a session nobody gets in.
    let foreign = http.get(format!("{url}/api/projects/{team}/persons/"));
    assert_eq!(foreign.send().await.unwrap().status(), 401);

    // The state of the installation is only for those who run it.
    let state = async |path: &str, header: &str, value: &str| {
        let request = http.get(format!("{url}{path}")).header(header, value);
        let answer = request.send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    };
    let pool = sqlx::PgPool::connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    let set = async |is_admin: bool| {
        sqlx::query("UPDATE users SET is_instance_admin = $1 WHERE email = $2")
            .bind(is_admin)
            .bind(format!("{person}@example.com"))
            .execute(&pool)
            .await
            .unwrap();
    };
    let key = http
        .post(format!("{url}/api/personal_api_keys/"))
        .header("cookie", &cookie)
        .header("origin", &url)
        .json(&json!({"label": "Numbers", "scopes": ["*"]}))
        .send()
        .await
        .unwrap();
    let key: Value = key.json().await.unwrap();
    let key = format!("Bearer {}", key["value"].as_str().unwrap());
    set(false).await;
    assert_eq!(
        state("/api/instance/status", "cookie", &cookie).await.0,
        403
    );
    assert_eq!(state("/_metrics", "authorization", &key).await.0, 403);
    set(true).await;
    let (status, body) = state("/api/instance/status", "cookie", &cookie).await;
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (status, &body["log"][0]["stream"]),
        (200, &json!("events")),
        "{body}"
    );
    assert!(body["clickhouse"]["version"].is_string() && body["postgres"]["version"].is_string());
    assert!(body["disks"][0]["total_bytes"].as_u64().unwrap() > 0);
    assert!(
        body["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|table| table["name"] == "events")
    );
    assert_eq!(state("/_metrics", "cookie", &cookie).await.0, 401);
    let (status, text) = state("/_metrics", "authorization", &key).await;
    assert_eq!(status, 200, "{text}");
    for name in [
        "log_size_bytes{stream=\"events\"}",
        "ingest_events_stored_total 3",
        "ingest_lag_seconds",
        "replay_blocks_total",
        "persons_outbox_rows",
        "flags_old_definitions_teams",
        "jobs_attempts_total{kind=\"alerts.find_due\"",
        "disk_free_bytes",
        "postgres_up 1",
    ] {
        assert!(text.contains(name), "{name} is not in {text}");
    }
    set(false).await;

    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(30), server).await;
    ended.unwrap().unwrap().unwrap();
}
