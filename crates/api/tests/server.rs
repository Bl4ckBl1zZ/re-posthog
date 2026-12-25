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
        "DATA_DIR" | "LOG_NAME" => Some(data.to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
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
    // Or the person below gets the id of the one that other tests expect.
    app_core::testing::seed(&app_core::testing::context()).await;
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

    // Otherwise the person here gets the id 1, which other tests expect to be theirs.
    app_core::testing::seed(&app_core::testing::context()).await;

    // A person signs up and gets a project.
    let person = uuid::Uuid::new_v4().simple().to_string();
    let answer = http
        .post(format!("{url}/api/signup/"))
        .header("origin", &url)
        .json(&json!({
            "email": format!("{person}@example.com"),
            "password": "correct horse battery staple 42",
            "organization_name": person,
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

    // Who closes the page stops the query, also if it ran for a while.
    let clickhouse = app_core::testing::context().clickhouse;
    let count = async || {
        let sql = "SELECT count() FROM system.processes \
                   WHERE query LIKE '%range(1000099)%' AND query NOT LIKE '%processes%'";
        let count = clickhouse.statement(sql).execute().await.unwrap();
        String::from_utf8_lossy(&count).trim().to_owned()
    };
    let slow = "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) x CROSS JOIN \
                (SELECT arrayJoin(range(1000099)) AS b) y WHERE cityHash64(a, b) = 1";
    let request = Client::new()
        .post(format!("{url}/api/environments/{team}/query/"))
        .header("cookie", &cookie)
        .header("origin", &url)
        .json(&json!({"query": {"kind": "HogQLQuery", "query": slow}}));
    let request = tokio::spawn(request.send());
    until("the start of a slow query", async || {
        (count().await == "1").then_some(())
    })
    .await;
    request.abort();
    let start = std::time::Instant::now();
    until("the end of a query that nobody wants", async || {
        (count().await == "0").then_some(())
    })
    .await;
    // Not only because it took too long.
    assert!(start.elapsed() < Duration::from_secs(15));

    // The person is there, and the page is served with its policy.
    let persons = get(&format!("/api/projects/{team}/persons/")).await;
    assert_eq!(persons["results"][0]["properties"]["plan"], "pro");
    // A browser gets the file of persons compressed, and it is whole.
    for encoding in ["gzip", "identity"] {
        let request = http.get(format!("{url}/api/projects/{team}/persons/export"));
        let request = request.header("cookie", &cookie);
        let answer = request.header("accept-encoding", encoding).send().await;
        let answer = answer.unwrap();
        assert_eq!(answer.status(), 200, "{encoding}");
        let is_packed = answer.headers().contains_key("content-encoding");
        assert_eq!(is_packed, encoding == "gzip");
        let file = answer.bytes().await.unwrap();
        let mut text = String::new();
        if is_packed {
            let mut file = flate2::read::GzDecoder::new(&file[..]);
            std::io::Read::read_to_string(&mut file, &mut text).unwrap();
        } else {
            text = String::from_utf8(file.to_vec()).unwrap();
        }
        assert_eq!(text.lines().count(), 2, "{encoding}: {text}");
        assert!(text.contains(&person), "{encoding}: {text}");
    }
    let page = http.get(&url).header("accept", "text/html").send().await;
    assert!(
        page.unwrap()
            .headers()
            .contains_key("content-security-policy")
    );

    // Its session is recorded once this is turned on, and can be played with its events.
    let on = json!({"session_recording_opt_in": true, "settings": {
        "capture_console_log_opt_in": true, "capture_performance_opt_in": true,
        "session_recording_sample_rate": null, "recording_domains": null,
        "session_recording_masking_config": {"maskAllInputs": true}}});
    let request = http
        .patch(format!("{url}/api/environments/{team}/"))
        .header("cookie", &cookie);
    let answer = request
        .header("origin", &url)
        .json(&on)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200, "{}", answer.text().await.unwrap());
    let settings = get(&format!("/api/environments/{team}/")).await;
    assert_eq!(settings["session_recording_opt_in"], true);
    assert_eq!(settings["settings"]["capture_performance_opt_in"], true);
    assert!(settings["replay_retention_days"].is_number());

    let session = uuid::Uuid::now_v7().to_string();
    let now =
        i64::try_from(uuid::Uuid::now_v7().get_timestamp().unwrap().to_unix().0).unwrap() * 1000;
    let snapshot = json!({"event": "$snapshot",
        "properties": {"token": token, "distinct_id": person, "$session_id": session, "$window_id": "w", "$snapshot_source": "web", "$snapshot_data": [
            {"type": 4, "timestamp": now - 3000, "data": {"href": "https://example.com/a", "width": 9, "height": 9}},
            {"type": 2, "timestamp": now - 3000, "data": {"node": {"type": 0, "id": 1, "childNodes": []}}},
            {"type": 3, "timestamp": now - 1000, "data": {"source": 2, "type": 2, "id": 1}}]}});
    let snapshots = json!([snapshot]);
    let clicked = json!({"event": "$autocapture", "distinct_id": person, "uuid": uuid::Uuid::now_v7(),
        "properties": {"$session_id": session, "$el_text": "Buy", "$current_url": "https://example.com/a"}});
    let recordings = format!("/api/projects/{team}/session_recordings");
    let recording = until("a recording", async || {
        // The settings of a project reach the capture side a little later.
        let events = json!({"api_key": token, "batch": [clicked]});
        for (path, body) in [("s", &snapshots), ("batch", &events)] {
            let request = http.post(format!("{url}/{path}/")).json(body);
            assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
        }
        let list = get(&format!(
            "{recordings}?date_from=-1d&order=start_time&direction=desc"
        ))
        .await;
        list["results"].get(0).cloned()
    })
    .await;
    assert_eq!(recording["id"], session);
    let blocks = get(&format!("{recordings}/{session}/blocks")).await;
    assert_eq!(blocks["results"][0]["window_id"], "w");
    let request = http
        .get(format!("{url}{recordings}/{session}/snapshots"))
        .header("cookie", &cookie);
    let lines = request.send().await.unwrap().text().await.unwrap();
    assert!(
        lines.starts_with("[\"w\",{") && lines.lines().count() >= 3,
        "{lines}"
    );

    // The query of the player, see `web/src/features/replay/api.ts`.
    let sql = "SELECT toString(uuid), event, toUnixTimestamp64Milli(timestamp),
           coalesce(properties.$current_url, properties.$screen_name, ''),
           coalesce(properties.$el_text, properties.$exception_message, '')
         FROM events
         WHERE $session_id = {session} AND timestamp >= toDateTime({from}) AND timestamp <= toDateTime({to})
         ORDER BY timestamp LIMIT 5000";
    let one =
        "SELECT properties FROM events WHERE $session_id = {session} AND toString(uuid) = {uuid}
         AND timestamp >= toDateTime({from}) AND timestamp <= toDateTime({to}) LIMIT 1";
    let query = async |sql: &str| {
        let values = json!({"session": session, "uuid": clicked["uuid"],
            "from": "2020-01-01T10:00:00.123Z", "to": "2099-01-01T10:00:00.123Z"});
        let query = json!({"query": {"kind": "HogQLQuery", "query": sql, "values": values}, "refresh": "force_blocking"});
        let request = http
            .post(format!("{url}/api/environments/{team}/query/"))
            .header("cookie", &cookie);
        let answer = request
            .header("origin", &url)
            .json(&query)
            .send()
            .await
            .unwrap();
        let status = answer.status();
        let body: Value = answer.json().await.unwrap();
        assert_eq!(status, 200, "{body}");
        body["results"].get(0).cloned()
    };
    let row = until("events of the session", async || query(sql).await).await;
    assert_eq!(row[0], clicked["uuid"]);
    assert!(
        row[2]
            .as_i64()
            .or_else(|| row[2].as_str()?.parse().ok())
            .is_some(),
        "{row}"
    );
    assert_eq!(
        (&row[3], &row[4]),
        (&json!("https://example.com/a"), &json!("Buy"))
    );
    let properties = query(one).await.unwrap()[0].clone();
    assert!(properties.to_string().contains("$el_text"), "{properties}");

    // An exception becomes an issue.
    let mut exception = event("$exception");
    exception["properties"]["$exception_list"] = json!([{"type": "TypeError", "value": "x"}]);
    let batch = json!({"api_key": token, "batch": [exception]});
    let request = http.post(format!("{url}/batch/")).json(&batch);
    assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
    let issue = until("issue", async || {
        let list = format!("{url}/api/projects/{team}/error_tracking/issues/query");
        let request = http.post(list).header("cookie", &cookie);
        let answer = request.header("origin", &url).json(&json!({})).send().await;
        let body: Value = answer.unwrap().json().await.unwrap();
        body["results"].get(0).cloned()
    })
    .await;
    assert_eq!(issue["name"], "TypeError");
    assert_eq!(issue["aggregations"]["occurrences"], 1);
    // Logs go in with the same token.
    let logs = json!({"resourceLogs": [{"scopeLogs": [{"logRecords": [
        {"severityText": "error", "body": {"stringValue": "it broke"}}]}]}]});
    let request = http.post(format!("{url}/i/v1/logs")).bearer_auth(token);
    assert_eq!(
        request.json(&logs).send().await.unwrap().status(),
        StatusCode::OK
    );
    until("logs", async || {
        let answer = http
            .post(format!("{url}/api/projects/{team}/logs/query/"))
            .header("cookie", &cookie)
            .header("origin", &url)
            .json(&json!({"query": {"severityLevels": ["error"]}}))
            .send()
            .await
            .unwrap();
        let body: Value = answer.json().await.unwrap();
        (body["results"][0]["body"] == "it broke").then_some(())
    })
    .await;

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
        "ingest_events_stored_total ",
        "ingest_lag_seconds",
        "replay_blocks_total",
        "persons_outbox_rows",
        "flags_old_definitions_teams",
        // Without a kind: the server of another test may have taken the jobs.
        "jobs_attempts_total",
        "disk_free_bytes",
        "postgres_up 1",
    ] {
        assert!(text.contains(name), "{name} is missing");
    }
    set(false).await;

    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(30), server).await;
    ended.unwrap().unwrap().unwrap();
}

/// Going back to an older version, for example. Nothing is lost, and it says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_newer_schema_stops_the_work_but_not_the_intake() {
    let name = format!("newer_{}", uuid::Uuid::new_v4().simple());
    let home = std::env::var("DATABASE_URL").unwrap();
    let home = sqlx::PgPool::connect(&home).await.unwrap();
    let create = sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}"));
    sqlx::raw_sql(create).execute(&home).await.unwrap();
    let options = home.connect_options().as_ref().clone().database(&name);
    let own = sqlx::PgPool::connect_with(options.clone()).await.unwrap();
    app_core::schema::migrate_postgres(&own).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (9000, 'later', true, '', 0)",
    )
    .execute(&own)
    .await
    .unwrap();

    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut config = config(data.path(), &url);
    config.database_url =
        app_core::config::Hidden(sqlx::ConnectOptions::to_url_lossy(&options).to_string());
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    let http = Client::new();
    let ready = async || {
        let answer = http.get(format!("{url}/_ready")).send().await.ok()?;
        Some((answer.status().as_u16(), answer.text().await.ok()?))
    };
    let problem = until("the reason", async || {
        ready()
            .await
            .filter(|(_, text)| text.contains("newer version"))
    })
    .await;
    assert_eq!(problem.0, 503);
    let body = json!({"api_key": "phc_any", "event": "kept", "distinct_id": "a", "uuid": uuid::Uuid::now_v7()});
    let answer = http.post(format!("{url}/e/")).json(&body).send().await;
    assert_eq!(answer.unwrap().status(), 200);

    let repair = "DELETE FROM _sqlx_migrations WHERE version = 9000";
    sqlx::raw_sql(repair).execute(&own).await.unwrap();
    until("ready", async || {
        ready().await.filter(|(status, _)| *status == 200)
    })
    .await;
    stop.cancel();
    server.await.unwrap().unwrap();
    own.close().await;
    let drop = sqlx::AssertSqlSafe(format!("DROP DATABASE {name} WITH (FORCE)"));
    sqlx::raw_sql(drop).execute(&home).await.unwrap();
}

/// For tests with servers that stop: those would take the jobs of other tests with them.
struct OwnDatabase {
    home: sqlx::PgPool,
    pool: sqlx::PgPool,
    name: String,
    url: String,
}

impl OwnDatabase {
    async fn new() -> Self {
        let name = format!("server_{}", uuid::Uuid::new_v4().simple());
        let home = std::env::var("DATABASE_URL").unwrap();
        let home = sqlx::PgPool::connect(&home).await.unwrap();
        let create = sqlx::AssertSqlSafe(format!("CREATE DATABASE {name}"));
        sqlx::raw_sql(create).execute(&home).await.unwrap();
        let options = home.connect_options().as_ref().clone().database(&name);
        let url = sqlx::ConnectOptions::to_url_lossy(&options).to_string();
        let pool = sqlx::PgPool::connect_with(options).await.unwrap();
        Self {
            home,
            pool,
            name,
            url,
        }
    }

    async fn drop(self) {
        self.pool.close().await;
        let drop = format!("DROP DATABASE {} WITH (FORCE)", self.name);
        let drop = sqlx::AssertSqlSafe(drop);
        sqlx::raw_sql(drop).execute(&self.home).await.unwrap();
    }
}

/// Status of a request that sends one event, and of `/_ready`.
async fn accepts(url: &str) -> Option<(u16, u16)> {
    let http = Client::new();
    let event = json!({"event": "a", "distinct_id": "a", "uuid": uuid::Uuid::now_v7()});
    let batch = json!({"api_key": "phc_nobody", "batch": [event]});
    let sent = http.post(format!("{url}/batch/")).json(&batch).send().await;
    let sent = sent.ok()?;
    if sent.status() == 503 {
        assert_eq!(sent.headers()["retry-after"], "30");
    }
    let ready = http.get(format!("{url}/_ready")).send().await.ok()?;
    Some((sent.status().as_u16(), ready.status().as_u16()))
}

/// A disk that fails must not end the pages, nor may anything be acknowledged on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_disk_that_fails_stops_the_intake_until_it_works() {
    let own = OwnDatabase::new().await;
    let data = tempfile::tempdir().unwrap();
    let start = async || {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = CancellationToken::new();
        let retry = Duration::from_millis(500);
        let mut config = config(data.path(), &url);
        config.database_url = app_core::config::Hidden(own.url.clone());
        let run = app_api::server::run_with(config, listener, stop.clone(), retry);
        (url, stop, tokio::spawn(run))
    };
    // The log cannot be opened: its place is taken.
    let log = data.path().join("log");
    std::fs::write(&log, "no directory").unwrap();
    let (url, _stop, server) = start().await;
    until("refused", async || {
        (accepts(&url).await? == (503, 503)).then_some(())
    })
    .await;
    let page = Client::new().get(format!("{url}/_health")).send().await;
    assert_eq!(page.unwrap().status(), 200);
    std::fs::remove_file(&log).unwrap();
    until("accepted", async || {
        (accepts(&url).await? == (200, 200)).then_some(())
    })
    .await;

    // It fails while it is in use, so the server ends with an error.
    let fail = async |url: String, server: tokio::task::JoinHandle<anyhow::Result<()>>| {
        std::fs::rename(&log, data.path().join("moved")).unwrap();
        let _ = accepts(&url).await;
        let ended = tokio::time::timeout(Duration::from_secs(40), server).await;
        assert!(ended.unwrap().unwrap().is_err());
        std::fs::rename(data.path().join("moved"), &log).unwrap();
    };
    fail(url, server).await;
    for _ in 0..2 {
        let (url, _stop, server) = start().await;
        until("accepted", async || {
            (accepts(&url).await? == (200, 200)).then_some(())
        })
        .await;
        fail(url, server).await;
    }
    // Three times now, so it does not trust the disk at once, but it stays up.
    let ends = std::fs::read_to_string(data.path().join("disk-errors")).unwrap();
    assert_eq!(ends.lines().count(), 3);
    let (url, stop, server) = start().await;
    until("accepted", async || {
        (accepts(&url).await? == (200, 200)).then_some(())
    })
    .await;
    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(40), server).await;
    ended.unwrap().unwrap().unwrap();
    own.drop().await;
}

fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// A volume that is not mounted, the wrong one, or a lost log: a new, empty log would
/// hide what is gone.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_log_of_the_database_is_used() {
    let own = OwnDatabase::new().await;
    let base = tempfile::tempdir().unwrap();
    let name = base.path().to_str().unwrap().to_owned();
    let settings = |data: &std::path::Path, url: &str| {
        let mut config = config(data, url);
        config.log_name.clone_from(&name);
        config.database_url = app_core::config::Hidden(own.url.clone());
        config
    };
    let start = async |data: &str| {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = CancellationToken::new();
        let config = settings(&base.path().join(data), &url);
        let retry = Duration::from_millis(500);
        let run = app_api::server::run_with(config, listener, stop.clone(), retry);
        (url, stop, tokio::spawn(run))
    };
    let answers = async |url: &str, expected: (u16, u16)| {
        until("the answer", async || {
            (accepts(url).await? == expected).then_some(())
        })
        .await;
    };
    let end = async |stop: CancellationToken, server: tokio::task::JoinHandle<_>| {
        stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(40), server).await;
        let ended: anyhow::Result<()> = ended.unwrap().unwrap();
        ended.unwrap();
    };
    let dir = |data: &str| base.path().join(data).join("log");
    // Events are taken before Postgres is asked about the log. A server that is stopped in between
    // tells it nothing, and one that is stopped later tells it all.
    let known = async |data: &str| {
        // After a checksum.
        let id = std::fs::read_to_string(dir(data).join("id")).unwrap();
        let id = id.split_whitespace().last().unwrap();
        until("the database knows the log", async || {
            let row = sqlx::query_scalar::<_, String>("SELECT id FROM disk_log WHERE name = $1");
            // The table is not there before the first migration.
            let known = row.bind(&name).fetch_optional(&own.pool).await.ok()??;
            (known == id).then_some(())
        })
        .await;
    };

    // The first start makes one, and the next one uses it.
    for _ in 0..2 {
        let (url, stop, server) = start("right").await;
        answers(&url, (200, 200)).await;
        known("right").await;
        end(stop, server).await;
    }
    let id = std::fs::read(dir("right").join("id")).unwrap();

    // Nothing is there. It stays up and makes nothing, until somebody wants a new one.
    std::fs::create_dir(base.path().join("empty")).unwrap();
    let (url, stop, server) = start("empty").await;
    answers(&url, (503, 503)).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(accepts(&url).await, Some((503, 503)));
    assert!(!dir("empty").exists());
    // The volume is mounted while it runs.
    std::fs::rename(dir("right"), dir("empty")).unwrap();
    answers(&url, (200, 200)).await;
    end(stop, server).await;
    std::fs::rename(dir("empty"), dir("right")).unwrap();
    assert_eq!(std::fs::read(dir("right").join("id")).unwrap(), id);

    let (url, stop, server) = start("empty").await;
    answers(&url, (503, 503)).await;
    let config = settings(&base.path().join("empty"), &url);
    app_api::disk::accept(&config).await.unwrap();
    answers(&url, (200, 200)).await;
    end(stop, server).await;

    // Now the first one is the wrong one.
    let (url, stop, server) = start("right").await;
    answers(&url, (503, 503)).await;
    end(stop, server).await;

    // A copy of the right one, as a restore makes it, is known.
    std::fs::rename(dir("empty").join("id"), dir("empty").join("copy-of")).unwrap();
    for _ in 0..2 {
        let (url, stop, server) = start("empty").await;
        answers(&url, (200, 200)).await;
        known("empty").await;
        end(stop, server).await;
    }

    // Only the database is from a backup, or only the data directory was copied by hand.
    let events = async || {
        let sql = "SELECT id, (ends->>'events')::bigint FROM disk_log WHERE name = $1";
        let row = sqlx::query_as::<_, (String, i64)>(sql).bind(&name);
        row.fetch_one(&own.pool).await.unwrap()
    };
    let (id, seen) = events().await;
    assert!(seen >= 2, "{seen}");
    // From before the last events: it goes on.
    let older = sqlx::query("UPDATE disk_log SET ends = '{\"events\": 1}' WHERE name = $1");
    older.bind(&name).execute(&own.pool).await.unwrap();
    copy(&dir("empty"), &dir("copied"));
    let (url, stop, server) = start("empty").await;
    answers(&url, (200, 200)).await;
    until("the database knows more", async || {
        (events().await.1 > seen).then_some(())
    })
    .await;
    end(stop, server).await;
    let now = events().await;
    assert!(now.0 == id && now.1 > seen, "{now:?}");
    // The copy was made before that, so it lacks something.
    let (url, stop, server) = start("copied").await;
    answers(&url, (503, 503)).await;
    end(stop, server).await;
    // The newest one is good, wherever it is.
    std::fs::remove_dir_all(dir("copied")).unwrap();
    copy(&dir("empty"), &dir("copied"));
    let (url, stop, server) = start("copied").await;
    answers(&url, (200, 200)).await;
    end(stop, server).await;
    // From before the database knew its log.
    let none = sqlx::query("DELETE FROM disk_log WHERE name = $1");
    none.bind(&name).execute(&own.pool).await.unwrap();
    let (url, stop, server) = start("copied").await;
    answers(&url, (200, 200)).await;
    known("copied").await;
    end(stop, server).await;
    assert_eq!(events().await.0, id);

    // The database is new, but there are files of an app that ran before.
    std::fs::create_dir_all(base.path().join("files/blobs/a")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut config = settings(&base.path().join("files"), &url);
    config.log_name.push_str("-new");
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    answers(&url, (503, 503)).await;
    assert!(!dir("files").exists());
    end(stop, server).await;
    own.drop().await;
}

/// One new error is one message, also if the server stops before it is sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_error_is_announced_once() {
    let own = OwnDatabase::new().await;
    let data = tempfile::tempdir().unwrap();
    let start = async || {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let stop = CancellationToken::new();
        let mut config = config(data.path(), &url);
        config.database_url = app_core::config::Hidden(own.url.clone());
        let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
        until("accepted", async || {
            (accepts(&url).await? == (200, 200)).then_some(())
        })
        .await;
        (url, stop, server)
    };
    let end = async |stop: CancellationToken, server: tokio::task::JoinHandle<_>| {
        stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(60), server).await;
        let ended: anyhow::Result<()> = ended.unwrap().unwrap();
        ended.unwrap();
    };
    let receiver = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(200))
        .mount(&receiver)
        .await;
    let (url, stop, server) = start().await;

    // Events of all tests are in the same ClickHouse.
    let random = uuid::Uuid::new_v4();
    let team = i64::try_from(random.as_u128() >> 90).unwrap() + 1_000_000;
    let token = format!("phc_{}", random.simple());
    let inputs = json!({"url": format!("{}/hook", receiver.uri()), "body": {
        "event": "{event.event}", "issue": "{event.distinct_id}", "url": "{event.url}",
        "name": "{event.properties.name}", "description": "{event.properties.description}"}});
    let seed = format!(
        "INSERT INTO organizations (id, name, slug) VALUES ('{random}', 'x', '{token}');
         INSERT INTO projects (id, organization_id, name) VALUES ({team}, '{random}', 'x');
         INSERT INTO teams (id, project_id, name, api_token) VALUES ({team}, {team}, 'x', '{token}');
         INSERT INTO destinations (team_id, name, template_id, filters, inputs) VALUES ({team}, 'x',
             'webhook', '{{\"events\": [{{\"id\": \"$error_tracking_issue_created\"}}]}}', '{inputs}');"
    );
    let seed = sqlx::raw_sql(sqlx::AssertSqlSafe(seed));
    seed.execute(&own.pool).await.unwrap();
    let send = async |url: &str| {
        let event = json!({"event": "$exception", "distinct_id": "ann",
            "uuid": uuid::Uuid::now_v7(), "properties": {
                "$exception_list": [{"type": "TypeError", "value": "x is undefined"}]}});
        let batch = json!({"api_key": token, "batch": [event]});
        let request = Client::new().post(format!("{url}/batch/")).json(&batch);
        assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
    };
    let count = async |sql: &'static str| -> i64 {
        let count = sqlx::query_scalar(sql).fetch_one(&own.pool).await;
        count.unwrap()
    };
    const ISSUES: &str = "SELECT count(*) FROM error_issues";
    const WAITING: &str = "SELECT count(*) FROM jobs WHERE kind = 'destinations.internal_event' \
        AND state IN ('ready', 'running')";

    // Nobody can read the destinations, so the message cannot go out before the end.
    let mut lock = own.pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE destinations IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    send(&url).await;
    until("an issue", async || {
        (count(ISSUES).await == 1).then_some(())
    })
    .await;
    assert_eq!(count(WAITING).await, 1);
    end(stop, server).await;
    assert_eq!(count(WAITING).await, 1);
    assert!(receiver.received_requests().await.unwrap().is_empty());
    lock.rollback().await.unwrap();

    let (url, stop, server) = start().await;
    until("a message", async || {
        let requests = receiver.received_requests().await?;
        (!requests.is_empty()).then_some(())
    })
    .await;
    // The same again says nothing new.
    send(&url).await;
    until("no work", async || {
        let seen = app_core::testing::context().clickhouse;
        let sql = "SELECT count() FROM events WHERE team_id = {team:Int64}";
        let seen = seen
            .statement(sql)
            .param("team", team)
            .execute()
            .await
            .ok()?;
        (seen.trim_ascii() == b"2" && count(WAITING).await == 0).then_some(())
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    end(stop, server).await;
    let requests = receiver.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let message: Value = requests[0].body_json().unwrap();
    let issue: uuid::Uuid = sqlx::query_scalar("SELECT id FROM error_issues")
        .fetch_one(&own.pool)
        .await
        .unwrap();
    assert_eq!(message["event"], "$error_tracking_issue_created");
    assert_eq!(message["issue"], issue.to_string());
    assert_eq!(message["name"], "TypeError");
    assert_eq!(message["description"], "x is undefined");
    let page = message["url"].as_str().unwrap();
    assert!(page.contains(&issue.to_string()), "{page}");
    own.drop().await;
}

/// Passes everything on to ClickHouse, but nothing new while it is held.
async fn slow_clickhouse(target: &str) -> (String, tokio::sync::watch::Sender<bool>) {
    let target = target.trim_start_matches("http://").trim_end_matches('/');
    let target = target.to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (hold, held) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let (target, mut held) = (target.clone(), held.clone());
            tokio::spawn(async move {
                let server = TcpStream::connect(target).await.unwrap();
                let (mut from_client, mut to_client) = client.into_split();
                let (mut from_server, mut to_server) = server.into_split();
                let answers = tokio::io::copy(&mut from_server, &mut to_client);
                let requests = async {
                    let mut buffer = vec![0; 1 << 16];
                    while let Ok(count @ 1..) = from_client.read(&mut buffer).await {
                        if held.wait_for(|held| !held).await.is_err() {
                            return;
                        }
                        if to_server.write_all(&buffer[..count]).await.is_err() {
                            return;
                        }
                    }
                };
                tokio::select! {
                    _ = answers => {}
                    () = requests => {}
                }
            });
        }
    });
    (url, hold)
}

/// As long as someone can bring a project back, nothing that it sent may be lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_deletion_loses_no_accepted_events() {
    let own = OwnDatabase::new().await;
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stop = CancellationToken::new();
    let mut config = config(data.path(), &url);
    config.database_url = app_core::config::Hidden(own.url.clone());
    let (clickhouse, hold) = slow_clickhouse(&config.clickhouse.url).await;
    config.clickhouse.url = clickhouse;
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    until("accepted", async || {
        (accepts(&url).await? == (200, 200)).then_some(())
    })
    .await;

    // Events of all tests are in the same ClickHouse.
    let random = uuid::Uuid::new_v4();
    let team = i64::try_from(random.as_u128() >> 90).unwrap() + 1_000_000;
    let token = format!("phc_{}", random.simple());
    let seed = format!(
        "INSERT INTO organizations (id, name, slug) VALUES ('{random}', 'x', '{token}');
         INSERT INTO projects (id, organization_id, name) VALUES ({team}, '{random}', 'x');
         INSERT INTO teams (id, project_id, name, api_token) VALUES ({team}, {team}, 'x', '{token}');"
    );
    let seed = sqlx::raw_sql(sqlx::AssertSqlSafe(seed));
    seed.execute(&own.pool).await.unwrap();
    // Its script never comes.
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let script = format!("http://{}/a.js", silent.local_addr().unwrap());
    let frame = json!({"platform": "web:javascript", "filename": script, "lineno": 1, "colno": 1});
    let errors = json!([{"type": "E", "stacktrace": {"type": "raw", "frames": [frame]}}]);
    let send = async |name: &str| {
        let mut event = json!({"event": name, "distinct_id": "ann", "uuid": uuid::Uuid::now_v7(),
            "properties": {"$set": {"last": name}}});
        if name == "$exception" {
            event["properties"]["$exception_list"] = errors.clone();
        }
        let batch = json!({"api_key": token, "batch": [event]});
        let request = Client::new().post(format!("{url}/batch/")).json(&batch);
        assert_eq!(request.send().await.unwrap().status(), StatusCode::OK);
    };
    let stored = async |expected: &str| {
        until(expected, async || {
            let sql = "SELECT arrayStringConcat(arraySort(groupUniqArray(event)), ' ')
                FROM events WHERE team_id = {team:Int64}";
            let direct = app_core::testing::context().clickhouse;
            let found = direct.statement(sql).param("team", team).execute().await;
            (found.ok()?.trim_ascii() == expected.as_bytes()).then_some(())
        })
        .await;
    };
    send("a-first").await;
    stored("a-first").await;

    // It waits in a file of its own until the project is deleted.
    send("$exception").await;
    until("waiting", async || {
        let files = std::fs::read_dir(data.path().join("ingest/waiting")).ok()?;
        (files.count() == 1).then_some(())
    })
    .await;

    // ClickHouse hangs, and someone deletes the project. Two are in the log by then, and
    // one arrives later. Nobody remembers the project after more than 5 seconds.
    hold.send(true).unwrap();
    send("b-hangs").await;
    send("c-waits").await;
    let mut transaction = own.pool.begin().await.unwrap();
    let what = app_deletion::What::Project(team);
    app_deletion::request(&mut transaction, what, None)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    tokio::time::sleep(Duration::from_secs(7)).await;
    send("d-later").await;
    hold.send(false).unwrap();
    stored("$exception a-first b-hangs c-waits d-later").await;

    // It comes back.
    let cancel = sqlx::raw_sql(
        "UPDATE projects SET deletion_requested_at = NULL;
         UPDATE data_deletions SET state = 'cancelled', finished_at = now();",
    );
    cancel.execute(&own.pool).await.unwrap();
    send("e-back").await;
    stored("$exception a-first b-hangs c-waits d-later e-back").await;
    let last: Value = sqlx::query_scalar("SELECT properties->'last' FROM persons")
        .fetch_one(&own.pool)
        .await
        .unwrap();
    assert_eq!(last, "e-back");

    // Once the row is gone, what arrives is dropped, and does not hold up the others.
    let gone = "UPDATE data_deletions SET state = 'running', finished_at = NULL;
         TRUNCATE teams CASCADE";
    sqlx::raw_sql(gone).execute(&own.pool).await.unwrap();
    tokio::time::sleep(Duration::from_secs(6)).await;
    send("f-too-late").await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    stored("$exception a-first b-hangs c-waits d-later e-back").await;
    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(60), server).await;
    let ended: anyhow::Result<()> = ended.unwrap().unwrap();
    ended.unwrap();
    own.drop().await;
}
