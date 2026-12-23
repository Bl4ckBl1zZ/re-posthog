//! Alerts and reports on the whole server: events go in, the real engine answers the
//! insights, and the messages arrive at a server on this machine.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use app_core::config::Config;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

async fn until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = check().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("{what} did not happen")
}

struct Person {
    http: Client,
    url: String,
    cookie: String,
    project: i64,
}

impl Person {
    async fn sign_up(url: &str) -> (Self, String) {
        let mut person = Self {
            http: Client::new(),
            url: url.into(),
            cookie: String::new(),
            project: 0,
        };
        let request = person.http.post(format!("{url}/api/signup/"));
        let email = format!("{}@example.com", Uuid::new_v4().simple());
        let body = json!({"email": email, "organization_name": "Test",
            "password": "correct horse battery staple 42"});
        let answer = request.header("origin", url).json(&body).send();
        let answer = answer.await.unwrap();
        let cookies = answer.headers().get_all("set-cookie").iter();
        let cookies = cookies.map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap());
        person.cookie = cookies.collect::<Vec<_>>().join("; ");
        let projects = person.send("GET", "/api/projects/", Value::Null).await;
        person.project = projects["results"][0]["id"].as_i64().unwrap();
        let token = projects["results"][0]["api_token"].as_str().unwrap();
        (person, token.into())
    }

    async fn send(&self, method: &str, path: &str, body: Value) -> Value {
        let method = method.parse().unwrap();
        let mut request = self.http.request(method, format!("{}{path}", self.url));
        if !body.is_null() {
            request = request.json(&body);
        }
        let request = request.header("cookie", &self.cookie);
        let answer = request.header("origin", &self.url).send().await.unwrap();
        let status = answer.status();
        let text = answer.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// In the project.
    async fn post(&self, path: &str, body: Value) -> Value {
        let path = format!("/api/projects/{}/{path}/", self.project);
        self.send("POST", &path, body).await
    }

    async fn insight(&self, name: &str, kind: &str, source: Value) -> i64 {
        let query = json!({"kind": kind, "source": source});
        let insight = json!({"name": name, "saved": true, "query": query});
        self.post("insights", insight).await["id"].as_i64().unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn insights_over_their_limit_send_one_message_each() {
    let receiver = MockServer::start().await;
    let ok = || ResponseTemplate::new(200);
    Mock::given(method("POST"))
        .respond_with(ok())
        .mount(&receiver)
        .await;

    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.clone()),
        "DATA_DIR" | "LOG_NAME" => Some(data.path().to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
        _ => std::env::var(name).ok(),
    });
    let stop = CancellationToken::new();
    let server = app_api::server::run(config.unwrap(), listener, stop.clone());
    let server = tokio::spawn(server);
    until("ready", async || {
        let answer = reqwest::get(format!("{url}/_ready")).await.ok()?;
        answer.status().is_success().then_some(())
    })
    .await;
    let (person, token) = Person::sign_up(&url).await;

    // Yesterday and today four people came, and one of them bought something. With both
    // days it does not matter if midnight passes during the test.
    let now = chrono::Utc::now();
    let mut events = vec![];
    for days in [0, 1] {
        for visitor in 0..4 {
            let mut event = |name: &str, seconds: i64| {
                let time = now - chrono::Duration::days(days) - chrono::Duration::seconds(seconds);
                events.push(json!({"event": name, "uuid": Uuid::new_v4(),
                    "distinct_id": format!("{days}-{visitor}-{token}"),
                    "timestamp": time.to_rfc3339(), "properties": {}}));
            };
            event("opened", 20);
            if visitor == 0 {
                event("bought", 10);
            }
        }
    }
    let batch = json!({"api_key": token, "batch": events});
    person.send("POST", "/batch/", batch).await;
    let count = json!({"kind": "HogQLQuery", "query": "SELECT count() AS total FROM events"});
    until("events", async || {
        let query = json!({"query": count, "refresh": "force_blocking"});
        let answer = person.post("query", query).await;
        (answer["results"][0][0] == 10).then_some(())
    })
    .await;

    let events_node = |name: &str| json!({"kind": "EventsNode", "event": name, "name": name});
    let trend = json!({"kind": "TrendsQuery", "interval": "day", "series": [events_node("opened")],
        "dateRange": {"date_from": "-7d"}});
    let funnel = json!({"kind": "FunnelsQuery", "dateRange": {"date_from": "-7d"},
        "series": [events_node("opened"), events_node("bought")]});
    let trend = person.insight("Opened", "InsightVizNode", trend).await;
    let funnel = person.insight("Bought", "InsightVizNode", funnel).await;
    let sql = person.insight("All", "DataVisualizationNode", count).await;

    let absolute = json!({"type": "absolute_value"});
    let limits = |kind: &str, lower: Value, upper: Value| json!({"configuration": {"type": kind, "bounds": {"lower": lower, "upper": upper}}});
    let mut alerts = vec![];
    for (name, insight, condition, threshold) in [
        (
            "trend",
            trend,
            absolute.clone(),
            limits("absolute", Value::Null, json!(3)),
        ),
        (
            "funnel",
            funnel,
            absolute.clone(),
            limits("absolute", json!(30), Value::Null),
        ),
        (
            "sql",
            sql,
            absolute.clone(),
            limits("absolute", Value::Null, json!(9)),
        ),
        (
            "rise",
            trend,
            json!({"type": "relative_increase"}),
            limits("percentage", Value::Null, json!(0.5)),
        ),
        (
            "quiet",
            trend,
            absolute,
            limits("absolute", json!(1), json!(4)),
        ),
    ] {
        // With the address first, so that the check at once has somebody to tell.
        let alert = json!({"name": name, "insight": insight, "subscribed_users": [],
            "condition": condition, "threshold": threshold, "enabled": false});
        let id = person.post("alerts", alert).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let hook = json!({"type": "webhook", "webhook_url": format!("{}/{name}", receiver.uri())});
        person
            .post(&format!("alerts/{id}/destinations"), hook)
            .await;
        let one = format!("/api/projects/{}/alerts/{id}/", person.project);
        person.send("PATCH", &one, json!({"enabled": true})).await;
        alerts.push((name, one));
    }
    // Every alert is checked by itself.
    for (name, one) in &alerts {
        let alert = until("a check", async || {
            let alert = person.send("GET", one, Value::Null).await;
            alert["last_checked_at"].is_string().then_some(alert)
        })
        .await;
        let value = &alert["checks"][0]["calculated_value"];
        let state = if *name == "quiet" {
            "Not firing"
        } else {
            "Firing"
        };
        assert_eq!(alert["state"], state, "{alert}");
        let expected = match *name {
            "trend" | "quiet" => json!(4.0),
            "funnel" => json!(25.0),
            "sql" => json!(10.0),
            // From nothing to four has no percentage.
            _ => Value::Null,
        };
        assert_eq!(*value, expected, "{name}");
    }
    let messages = async || {
        let requests = receiver.received_requests().await.unwrap();
        let bodies = requests.iter().map(|request| {
            let body: Value = request.body_json().unwrap();
            (request.url.path().to_owned(), body)
        });
        bodies.collect::<Vec<_>>()
    };
    until("four messages", async || {
        (messages().await.len() >= 4).then_some(())
    })
    .await;
    // Another look, as after a restart, finds nothing that is due.
    let config = std::env::var("DATABASE_URL").unwrap();
    let pool = sqlx::PgPool::connect(&config).await.unwrap();
    sqlx::query("INSERT INTO jobs (kind) VALUES ('alerts.find_due')")
        .execute(&pool)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut sent = messages().await;
    sent.sort_by(|a, b| a.0.cmp(&b.0));
    let paths: Vec<_> = sent.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["/funnel", "/rise", "/sql", "/trend"], "{sent:?}");
    assert_eq!(sent[0].1["calculated_value"], 25.0);
    assert!(
        sent[3].1["breaches"][0]
            .as_str()
            .unwrap()
            .contains("(4) is more than")
    );

    // A report shows the same numbers as a table.
    let report = json!({"insight": trend, "target_type": "slack", "frequency": "daily",
        "target_value": format!("{}/report", receiver.uri()), "interval": 1,
        "start_date": "2026-01-05T09:00:00Z"});
    let report = person.post("subscriptions", report).await;
    let text = until("a report", async || {
        let mut messages = messages().await.into_iter();
        let (_, body) = messages.find(|(path, _)| path == "/report")?;
        Some(body["text"].as_str().unwrap().to_owned())
    })
    .await;
    assert!(text.contains("opened") && text.contains("4"), "{text}");
    let yesterday = (now - chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let row = text.lines().find(|line| line.starts_with(&yesterday));
    assert!(row.is_some_and(|row| row.ends_with('4')), "{text}");
    let path = format!("subscriptions/{}/deliveries", report["id"]);
    let path = format!("/api/projects/{}/{path}/", person.project);
    until("the end of the delivery", async || {
        let deliveries = person.send("GET", &path, Value::Null).await;
        (deliveries["results"][0]["status"] == "completed").then_some(())
    })
    .await;

    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(30), server).await;
    ended.unwrap().unwrap().unwrap();
}
