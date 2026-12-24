//! Alerts and subscriptions on the lane's databases: the API, the checks, and what is sent.
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use app_core::config::{Email, Hidden};
use app_core::context::Context;
use app_core::jobs::JobError;
use app_core::teams::Team;
use app_core::testing::{self, FakeQueries, RecordedJobs};
use axum::Router;
use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[derive(Debug, Clone)]
struct Sent {
    to: String,
    /// With its headers.
    raw: String,
}

/// A mail server. The sender in `app_core` keeps the first one that a process uses, so
/// these tests need a process each, as `nextest` does it.
#[derive(Default)]
struct Mails {
    sent: Mutex<Vec<Sent>>,
    /// The answer to the next mail. Nothing hangs up.
    answer: Mutex<Option<&'static str>>,
}

impl Mails {
    async fn serve(self: Arc<Self>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("smtp://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(self.clone().talk(stream));
            }
        });
        url
    }

    async fn talk(self: Arc<Self>, stream: tokio::net::TcpStream) {
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"220 test\r\n").await.unwrap();
        let (mut to, mut raw) = (String::new(), None::<String>);
        while let Ok(Some(line)) = lines.next_line().await {
            let reply = match (&mut raw, line.as_str()) {
                (Some(_), ".") => {
                    let raw = raw.take().unwrap();
                    match self.answer.lock().unwrap().take() {
                        Some("") => return,
                        Some(answer) => answer,
                        None => {
                            self.sent.lock().unwrap().push(Sent {
                                to: to.clone(),
                                raw,
                            });
                            "250 ok"
                        }
                    }
                }
                (Some(raw), line) => {
                    *raw += line;
                    raw.push('\n');
                    continue;
                }
                (None, "DATA") => {
                    raw = Some(String::new());
                    "354 go on"
                }
                (None, line) => {
                    if let Some(address) = line.strip_prefix("RCPT TO:<") {
                        to = address.split('>').next().unwrap().to_owned();
                    }
                    "250 ok"
                }
            };
            write
                .write_all(format!("{reply}\r\n").as_bytes())
                .await
                .unwrap();
        }
    }
}

struct Server {
    context: Context,
    router: Router,
    team: Team,
    other: Team,
    mails: Arc<Mails>,
    jobs: RecordedJobs,
    insight: i64,
}

fn series(data: &[i64]) -> Value {
    let days: Vec<_> = (1..=data.len())
        .map(|day| format!("2026-12-{day:02}"))
        .collect();
    json!([{"label": "Views", "data": data, "days": days}])
}

impl Server {
    /// The last complete day of the insight has 20 views.
    async fn new() -> Self {
        Self::with(series(&[10, 20, 1]), true).await
    }

    async fn with(results: Value, mail: bool) -> Self {
        let base = testing::context();
        testing::seed(&base).await;
        let mut team = testing::new_team(&base).await;
        team.timezone = "Europe/Berlin".into();
        sqlx::query("UPDATE teams SET timezone = $2 WHERE id = $1")
            .bind(team.id)
            .bind(&team.timezone)
            .execute(&base.postgres)
            .await
            .unwrap();
        // Some tests change its rules.
        team.organization_id = testing::own_organization(&base, &team).await;
        sqlx::query(
            "INSERT INTO organization_members (organization_id, user_id, level) VALUES ($1, 1, 15)",
        )
        .bind(team.organization_id)
        .execute(&base.postgres)
        .await
        .unwrap();
        let other = testing::new_team(&base).await;
        let mails = Arc::new(Mails::default());
        let jobs = RecordedJobs::default();
        let mut config = (*base.config).clone();
        // The webhooks of these tests are on this machine.
        config.allow_private_network = true;
        if mail {
            config.email = Some(Email {
                smtp_url: Hidden(mails.clone().serve().await),
                from: "alerts@example.com".into(),
            });
        }
        let fakes = testing::context_with(vec![team.clone(), other.clone()]);
        let context = Context {
            config: Arc::new(config),
            jobs: Arc::new(jobs.clone()),
            query: Arc::new(FakeQueries {
                results,
                ..FakeQueries::default()
            }),
            ..fakes
        };
        let router = app_alerts::routes()
            .split_for_parts()
            .0
            .with_state(context.clone());
        let mut server = Self {
            context,
            router,
            team,
            other,
            mails,
            jobs,
            insight: 0,
        };
        server.insight = server.new_insight(server.team.id.0).await;
        server
    }

    async fn new_insight(&self, team: i64) -> i64 {
        let short = Uuid::new_v4().simple().to_string();
        let query = json!({"kind": "InsightVizNode",
            "source": {"kind": "TrendsQuery", "interval": "day", "series": []}});
        sqlx::query_scalar(
            "INSERT INTO insights (team_id, short_id, name, query)
             VALUES ($1, $2, 'Views <all>', $3) RETURNING id",
        )
        .bind(team)
        .bind(&short[..8])
        .bind(query)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }

    async fn send_as(&self, who: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if !who.is_empty() {
            request = request.header("authorization", format!("Test {who}"));
        }
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let request = request.body(body).unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        let status = answer.status().as_u16();
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        let text = || Value::String(String::from_utf8_lossy(&body).into());
        (
            status,
            serde_json::from_slice(&body).unwrap_or_else(|_| text()),
        )
    }

    /// In the project of the test, as someone who has access.
    async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let team = self.team.id.0;
        let path = format!("/api/projects/{team}/{path}");
        self.send_as(&team.to_string(), method, &path, body).await
    }

    #[track_caller]
    fn alert(&self, change: Value) -> Value {
        let mut alert = json!({
            "insight": self.insight, "name": "Many views", "subscribed_users": [1],
            "condition": {"type": "absolute_value"},
            "threshold": {"configuration": {"type": "absolute", "bounds": {"upper": 15}}},
            "config": {"type": "TrendsAlertConfig", "series_index": 0},
            "calculation_interval": "hourly",
        });
        for (name, value) in change.as_object().unwrap() {
            alert[name] = value.clone();
        }
        alert
    }

    async fn new_alert(&self, change: Value) -> String {
        let (status, alert) = self.send("POST", "alerts/", self.alert(change)).await;
        assert_eq!(status, 201, "{alert}");
        alert["id"].as_str().unwrap().to_owned()
    }

    async fn run(&self, kind: &str, payload: Value) -> Result<(), JobError> {
        let handlers = app_alerts::jobs();
        let handler = handlers
            .iter()
            .find(|handler| handler.kind() == kind)
            .unwrap();
        handler
            .run(&self.context, payload, CancellationToken::new())
            .await
    }

    async fn check(&self, alert: &str) {
        self.run("alerts.check", json!({"alert": alert}))
            .await
            .unwrap();
    }

    /// The payloads of the jobs of a kind that were added since the last call.
    fn take(&self, kind: &str) -> Vec<Value> {
        let mut jobs = self.jobs.0.lock().unwrap();
        let (found, rest) = jobs.drain(..).partition(|job| job.kind == kind);
        *jobs = rest;
        let found: Vec<app_core::jobs::NewJob> = found;
        found.into_iter().map(|job| job.payload).collect()
    }

    /// Runs the waiting jobs that send messages.
    async fn send_all(&self) -> Vec<Result<(), JobError>> {
        let mut results = vec![];
        for payload in self.take("alerts.send") {
            results.push(self.run("alerts.send", payload).await);
        }
        results
    }

    async fn make_due(&self, table: &str, column: &str, id: &str) {
        let sql = format!(
            "UPDATE {table} SET {column} = now() - interval '1 minute' WHERE id::text = $1"
        );
        let done = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(id);
        done.execute(&self.context.postgres).await.unwrap();
    }

    /// The latest message to somebody, as it is written before it is sent.
    async fn written(&self) -> (String, String, String) {
        let row: (String, Value) = sqlx::query_as(
            "SELECT subject, body FROM outgoing_messages WHERE team_id = $1 AND channel = 'email'
             ORDER BY created_at DESC, recipient LIMIT 1",
        )
        .bind(self.team.id)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap();
        let text = |name: &str| row.1[name].as_str().unwrap().to_owned();
        (row.0.clone(), text("text"), text("html"))
    }

    fn mails(&self) -> usize {
        self.mails.sent.lock().unwrap().len()
    }
}

#[tokio::test]
async fn an_alert_fires_and_sends_each_message_once() {
    let server = Server::new().await;
    let hook = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&hook)
        .await;
    let id = server.new_alert(json!({})).await;
    let secret = format!("{}/services/secret", hook.uri());
    let body = json!({"type": "slack", "webhook_url": secret});
    let (status, _) = server
        .send("POST", &format!("alerts/{id}/destinations/"), body)
        .await;
    assert_eq!(status, 201);

    // The new alert is due at once.
    server.run("alerts.find_due", json!({})).await.unwrap();
    let due = server.take("alerts.check");
    assert!(due.contains(&json!({"alert": id})));
    server.check(&id).await;
    // The job runs again, for example since its worker was thought to be dead.
    server.check(&id).await;
    let sends = server.take("alerts.send");
    assert_eq!(sends.len(), 2);
    let (subject, text, html) = server.written().await;
    for payload in sends.iter().chain(&sends) {
        server.run("alerts.send", payload.clone()).await.unwrap();
    }
    assert_eq!(server.mails(), 1);
    let mail = server.mails.sent.lock().unwrap()[0].clone();
    assert_eq!(mail.to, "user1@example.com");
    assert!(mail.raw.contains("is firing"), "{}", mail.raw);
    assert_eq!(subject, "Alert \"Many views\" is firing");
    assert!(
        text.contains("(20) is more than upper threshold (15)"),
        "{text}"
    );
    assert!(html.contains("Views &lt;all&gt;"));
    let requests = hook.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let sent: Value = requests[0].body_json().unwrap();
    assert!(
        sent["text"]
            .as_str()
            .unwrap()
            .starts_with("*Alert \"Many views\" is firing*")
    );

    let (_, alert) = server
        .send("GET", &format!("alerts/{id}/"), Value::Null)
        .await;
    assert_eq!(
        (&alert["state"], &alert["last_value"]),
        (&json!("Firing"), &json!(20.0))
    );
    assert_eq!(alert["checks_total"], 1);
    let check = &alert["checks"][0];
    assert_eq!(check["targets_notified"], true);
    assert_eq!(check["deliveries"].as_array().unwrap().len(), 2, "{check}");
    assert!(
        check["deliveries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|to| to["status"] == "accepted")
    );
    // The address of the webhook is a secret.
    assert!(!alert.to_string().contains("secret"));
    let (_, list) = server
        .send("GET", &format!("alerts/{id}/destinations"), Value::Null)
        .await;
    assert_eq!(list[0]["webhook_url"], "https://127.0.0.1");

    // It is not due again before the next hour, and then sends again.
    server.check(&id).await;
    assert!(server.take("alerts.send").is_empty());
    server.make_due("alerts", "next_check_at", &id).await;
    server.check(&id).await;
    assert_eq!(server.send_all().await.len(), 2);
}

#[tokio::test]
async fn an_alert_can_tell_only_once_until_it_has_ended() {
    let server = Server::new().await;
    let once = json!({"type": "TrendsAlertConfig", "series_index": 0, "once": true,
        "cooldown_minutes": 60});
    let id = server.new_alert(json!({"config": once})).await;
    let messages = async || {
        server.make_due("alerts", "next_check_at", &id).await;
        server.check(&id).await;
        server.take("alerts.send").len()
    };
    let change = async |sql: &str| {
        let sql = format!("UPDATE alerts SET {sql} WHERE id::text = $1");
        let done = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&id);
        done.execute(&server.context.postgres).await.unwrap();
    };
    assert_eq!(messages().await, 1);
    assert_eq!(messages().await, 0);
    // It has ended and fires again, but too soon after the first message.
    change("state = 'Not firing'").await;
    assert_eq!(messages().await, 0);
    let long_ago = "state = 'Not firing', last_notified_at = now() - interval '2 hours'";
    change(long_ago).await;
    assert_eq!(messages().await, 1);
}

#[tokio::test]
async fn an_alert_can_tell_that_it_has_ended() {
    let server = Server::new().await;
    let config = json!({"type": "TrendsAlertConfig", "series_index": 0, "notify_on_end": true});
    let id = server.new_alert(json!({"config": config})).await;
    let silent = server.new_alert(json!({})).await;
    // It ends when the limit is above the value. Set here, as a change by a person starts anew.
    let limit = async |id: &str, upper: i64| {
        let sql = "UPDATE alerts SET threshold = jsonb_set(threshold,
             '{configuration,bounds,upper}', to_jsonb($2::bigint)) WHERE id::text = $1";
        let done = sqlx::query(sql).bind(id).bind(upper);
        done.execute(&server.context.postgres).await.unwrap();
        server.make_due("alerts", "next_check_at", id).await;
        server.check(id).await;
        server.take("alerts.send").len()
    };
    // Nothing has begun yet, so nothing ends.
    assert_eq!(limit(&id, 100).await, 0);
    assert_eq!(limit(&id, 15).await, 1);
    assert_eq!(limit(&id, 100).await, 1);
    let (subject, text, _) = server.written().await;
    assert_eq!(subject, "Alert \"Many views\" has ended");
    assert!(text.contains("back to normal (20)"), "{text}");
    assert_eq!(limit(&id, 100).await, 0);
    assert_eq!(limit(&silent, 15).await, 1);
    assert_eq!(limit(&silent, 100).await, 0);
}

#[tokio::test]
async fn an_alert_on_logs_tells_its_end_and_leads_to_its_own_page() {
    let server = Server::new().await;
    // As the page of logs saves it, only on another kind of insight.
    let config = json!({"type": "TrendsAlertConfig", "series_index": 0, "once": true,
        "cooldown_minutes": 0, "notify_on_end": true,
        "logs": {"filter": {"searchTerm": "timeout"}, "trigger": {"threshold": 100}}});
    let id = server.new_alert(json!({"config": config})).await;
    let check = async |upper: i64| {
        let sql = "UPDATE alerts SET threshold = jsonb_set(threshold,
             '{configuration,bounds,upper}', to_jsonb($2::bigint)) WHERE id::text = $1";
        let done = sqlx::query(sql).bind(&id).bind(upper);
        done.execute(&server.context.postgres).await.unwrap();
        server.make_due("alerts", "next_check_at", &id).await;
        server.check(&id).await;
        server.take("alerts.send").len()
    };
    assert_eq!(check(15).await, 1);
    // It still fires, and was told once.
    assert_eq!(check(15).await, 0);
    assert_eq!(check(100).await, 1);
    let (subject, text, _) = server.written().await;
    assert_eq!(subject, "Alert \"Many views\" has ended");
    assert!(text.contains(&format!("logs/alerts/{id}")), "{text}");
}

#[tokio::test]
async fn a_new_alert_brings_its_chats() {
    let server = Server::new().await;
    let hook = MockServer::start().await;
    let chat = |url: &str| json!([{"type": "slack", "webhook_url": url}]);
    let id = server
        .new_alert(json!({"subscribed_users": [], "destinations": chat(&hook.uri())}))
        .await;
    let path = format!("alerts/{id}/destinations/");
    let (_, list) = server.send("GET", &path, Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    // Without its chats, there is no alert either.
    let count = async || server.send("GET", "alerts/", Value::Null).await.1["count"].clone();
    let before = count().await;
    let bad = server.alert(json!({"destinations": chat("#general")}));
    let (status, error) = server.send("POST", "alerts/", bad).await;
    assert_eq!((status, &error["attr"]), (400, &json!("webhook_url")));
    assert_eq!(count().await, before);
    let change = json!({"destinations": []});
    let path = format!("alerts/{id}/");
    assert_eq!(server.send("PATCH", &path, change).await.0, 400);
}

#[tokio::test]
async fn lists_are_filtered_and_sorted() {
    let server = Server::new().await;
    let names = async |path: &str, field: &str| {
        let (status, list) = server.send("GET", path, Value::Null).await;
        assert_eq!(status, 200, "{list}");
        let rows = list["results"].as_array().unwrap().iter();
        rows.map(|row| row[field].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let firing = server.new_alert(json!({"name": "b"})).await;
    server.new_alert(json!({"name": "C"})).await;
    server.new_alert(json!({"name": "a"})).await;
    server.check(&firing).await;
    // What fires comes first, then the newest.
    assert_eq!(names("alerts/", "name").await, ["b", "a", "C"]);
    assert_eq!(names("alerts/?order=name", "name").await, ["a", "b", "C"]);
    assert_eq!(names("alerts/?order=-name", "name").await, ["C", "b", "a"]);
    assert_eq!(
        names("alerts/?order=-last_checked_at", "name").await[0],
        "b"
    );
    let nobody = format!("alerts/?created_by={}", Uuid::new_v4());
    assert!(names(&nobody, "name").await.is_empty());
    let with = server.new_dashboard(&[server.insight]).await;
    let without = server.new_dashboard(&[]).await;
    let on = |dashboard: i64| format!("alerts/?dashboard={dashboard}");
    assert_eq!(names(&on(with), "name").await.len(), 3);
    assert!(names(&on(without), "name").await.is_empty());

    server.new_subscription(json!({"title": "Two"})).await;
    let other = json!({"title": "One", "insight": null, "dashboard": with});
    server.new_subscription(other).await;
    let list = "subscriptions/";
    let sorted = names("subscriptions/?order=title", "title").await;
    assert_eq!(sorted, ["One", "Two"]);
    let only = names("subscriptions/?resource_type=insight", "title").await;
    assert_eq!(only, ["Two"]);
    for bad in ["order=password", "order=--title", "resource_type=x"] {
        let (status, _) = server
            .send("GET", &format!("{list}?{bad}"), Value::Null)
            .await;
        assert_eq!(status, 400, "{bad}");
    }
    let bad = server.send("GET", "alerts/?order=state", Value::Null);
    assert_eq!(bad.await.0, 400);
}

#[tokio::test]
async fn a_message_is_only_sent_again_if_it_surely_did_not_arrive() {
    let server = Server::new().await;
    for (answer, again, state) in [
        ("451 later", true, "accepted"),
        ("", false, "unknown"),
        ("550 never", false, "failed"),
    ] {
        let id = server.new_alert(json!({})).await;
        server.check(&id).await;
        let before = server.mails();
        *server.mails.answer.lock().unwrap() = Some(answer);
        let payload = server.take("alerts.send").remove(0);
        let first = server.run("alerts.send", payload.clone()).await;
        assert_eq!(first.is_err(), again, "{answer}");
        server.run("alerts.send", payload.clone()).await.unwrap();
        server.run("alerts.send", payload).await.unwrap();
        assert_eq!(server.mails() - before, usize::from(again), "{answer}");
        let (_, alert) = server
            .send("GET", &format!("alerts/{id}/"), Value::Null)
            .await;
        assert_eq!(alert["checks"][0]["deliveries"][0]["status"], state);
    }

    // The process ended in the middle of sending.
    let id = server.new_alert(json!({})).await;
    server.check(&id).await;
    let before = server.mails();
    let sending = "UPDATE outgoing_messages SET state = 'sending' WHERE alert_id::text = $1";
    sqlx::query(sending)
        .bind(&id)
        .execute(&server.context.postgres)
        .await
        .unwrap();
    assert!(server.send_all().await[0].is_ok());
    assert_eq!(server.mails(), before);
    let (_, alert) = server
        .send("GET", &format!("alerts/{id}/"), Value::Null)
        .await;
    assert_eq!(alert["checks"][0]["deliveries"][0]["status"], "unknown");
}

#[tokio::test]
async fn webhooks_that_are_busy_are_tried_again_and_others_not() {
    let server = Server::new().await;
    for (status, requests) in [(503, 2), (429, 2), (500, 1), (302, 1)] {
        let hook = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&hook)
            .await;
        let id = server.new_alert(json!({"subscribed_users": []})).await;
        let body = json!({"type": "webhook", "webhook_url": hook.uri()});
        let path = format!("alerts/{id}/destinations/webhook/");
        assert_eq!(server.send("POST", &path, body).await.0, 201);
        server.check(&id).await;
        let payload = server.take("alerts.send").remove(0);
        for _ in 0..2 {
            let _ = server.run("alerts.send", payload.clone()).await;
        }
        let received = hook.received_requests().await.unwrap();
        assert_eq!(received.len(), requests, "{status}");
        let sent: Value = received[0].body_json().unwrap();
        assert_eq!(sent["alert_name"], "Many views");
        assert_eq!(
            (&sent["event"], &sent["is_test"]),
            (&json!("$insight_alert_firing"), &json!(false))
        );
    }
}

#[tokio::test]
async fn quiet_alerts_and_snoozed_ones_send_nothing() {
    let server = Server::new().await;
    let limits = json!({"configuration": {"type": "absolute", "bounds": {"upper": 50}}});
    let quiet = server.new_alert(json!({"threshold": limits})).await;
    server.check(&quiet).await;
    let snoozed = server.new_alert(json!({})).await;
    let path = format!("alerts/{snoozed}/");
    let (status, alert) = server
        .send("PATCH", &path, json!({"snoozed_until": "2h"}))
        .await;
    assert_eq!(
        (status, &alert["state"]),
        (200, &json!("Snoozed")),
        "{alert}"
    );
    server.check(&snoozed).await;
    let off = server.new_alert(json!({"enabled": false})).await;
    server.check(&off).await;
    // A check that was asked for before the change finds nothing to do.
    server.take("alerts.check");
    server.run("alerts.find_due", json!({})).await.unwrap();
    let due = server.take("alerts.check");
    assert!(
        due.iter()
            .all(|due| due["alert"] != *snoozed && due["alert"] != *off)
    );
    assert!(server.take("alerts.send").is_empty());

    let (_, alert) = server
        .send("GET", &format!("alerts/{quiet}/"), Value::Null)
        .await;
    assert_eq!(
        (&alert["state"], &alert["checks"][0]["calculated_value"]),
        (&json!("Not firing"), &json!(20.0))
    );
    let (_, alert) = server
        .send("PATCH", &path, json!({"snoozed_until": null}))
        .await;
    assert_eq!(
        (&alert["state"], &alert["snoozed_until"]),
        (&json!("Not firing"), &Value::Null)
    );
    server.check(&snoozed).await;
    assert_eq!(server.take("alerts.send").len(), 1);
}

#[tokio::test]
async fn an_alert_that_breaks_says_so_once() {
    let server = Server::with(series(&[10, 20, 1]), true).await;
    let id = server.new_alert(json!({})).await;
    // Somebody turns the insight into something else.
    sqlx::query("UPDATE insights SET query = '{\"kind\": \"PathsQuery\"}' WHERE id = $1")
        .bind(server.insight)
        .execute(&server.context.postgres)
        .await
        .unwrap();
    for messages in [1, 0] {
        server.make_due("alerts", "next_check_at", &id).await;
        server.check(&id).await;
        if messages == 1 {
            let (subject, ..) = server.written().await;
            assert_eq!(subject, "Alert \"Many views\" could not be checked");
        }
        assert_eq!(server.send_all().await.len(), messages);
    }
    let path = format!("alerts/{id}/");
    let (_, alert) = server.send("GET", &path, Value::Null).await;
    assert_eq!(alert["state"], "Errored");
    assert!(
        alert["checks"][0]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("trends")
    );
    // It can still be turned off, but not on again.
    assert_eq!(
        server
            .send("PATCH", &path, json!({"enabled": false}))
            .await
            .0,
        200
    );
    let (status, error) = server.send("PATCH", &path, json!({"enabled": true})).await;
    assert_eq!((status, &error["attr"]), (400, &json!("insight")));
}

#[tokio::test]
async fn alerts_can_be_changed_and_deleted() {
    let server = Server::new().await;
    let id = server.new_alert(json!({})).await;
    server.check(&id).await;
    let path = format!("alerts/{id}/");
    let change = json!({
        "name": "Other", "schedule_start_time": "9:05", "calculation_interval": "daily",
        "schedule_restriction": {"blocked_windows": [{"start": "22:00", "end": "06:00"}]},
        "threshold": {"configuration": {"type": "absolute", "bounds": {"lower": 1}}},
        "skip_weekend": true, "subscribed_users": [],
    });
    let (status, alert) = server.send("PATCH", &path, change).await;
    assert_eq!(status, 200, "{alert}");
    assert_eq!(
        (&alert["name"], &alert["schedule_start_time"]),
        (&json!("Other"), &json!("09:05"))
    );
    assert_eq!(
        (&alert["state"], &alert["subscribed_users"]),
        (&json!("Not firing"), &json!([]))
    );
    assert_eq!(alert["condition"], json!({"type": "absolute_value"}));
    let (_, list) = server
        .send("GET", "alerts/?search=OTH&limit=1", Value::Null)
        .await;
    assert_eq!(
        (&list["count"], &list["results"][0]["id"]),
        (&json!(1), &json!(id))
    );
    assert_eq!(server.send("DELETE", &path, Value::Null).await.0, 204);
    assert_eq!(server.send("GET", &path, Value::Null).await.0, 404);
}

#[tokio::test]
async fn bad_alerts_are_refused() {
    let server = Server::new().await;
    let foreign = server.new_insight(server.other.id.0).await;
    for (change, attr) in [
        (json!({"insight": foreign}), "insight"),
        (json!({"insight": null}), "insight"),
        (json!({"subscribed_users": null}), "subscribed_users"),
        (
            json!({"subscribed_users": [987_654_321]}),
            "subscribed_users",
        ),
        (
            json!({"subscribed_users": [Uuid::new_v4()]}),
            "subscribed_users",
        ),
        (json!({"threshold": null}), "threshold"),
        (json!({"condition": {"type": "x"}}), "condition"),
        (json!({"config": {"type": "HogQLAlertConfig"}}), "config"),
        (
            json!({"detector_config": {"type": "llm"}}),
            "detector_config",
        ),
        (
            json!({"calculation_interval": "yearly"}),
            "calculation_interval",
        ),
        (
            json!({"schedule_start_time": "25:00"}),
            "schedule_start_time",
        ),
        (
            json!({"schedule_restriction": {"blocked_windows": [{}]}}),
            "schedule_restriction",
        ),
        (
            json!({"snoozed_until": "2020-01-01T00:00:00Z"}),
            "snoozed_until",
        ),
        (
            json!({"evaluation_delay_intervals": 101}),
            "evaluation_delay_intervals",
        ),
        (json!({"name": "a".repeat(256)}), "name"),
    ] {
        let (status, error) = server
            .send("POST", "alerts/", server.alert(change.clone()))
            .await;
        assert_eq!(
            (status, &error["attr"]),
            (400, &json!(attr)),
            "{change} {error}"
        );
    }
    let id = server.new_alert(json!({})).await;
    let mut config = (*server.context.config).clone();
    config.allow_private_network = false;
    let context = Context {
        config: Arc::new(config),
        ..server.context.clone()
    };
    let router = app_alerts::routes().split_for_parts().0.with_state(context);
    let strict = Server { router, ..server };
    for address in [
        "http://127.0.0.1/",
        "http://169.254.169.254/latest",
        "ftp://a.example",
        "x",
    ] {
        let body = json!({"type": "webhook", "webhook_url": address});
        let path = format!("alerts/{id}/destinations/");
        let (status, error) = strict.send("POST", &path, body).await;
        assert_eq!(
            (status, &error["attr"]),
            (400, &json!("webhook_url")),
            "{address}"
        );
    }
}

/// Of alerts and subscriptions, also for addresses that were saved when it was allowed.
#[tokio::test]
async fn webhooks_do_not_call_this_machine() {
    let server = Server::new().await;
    let trap = testing::Trap::new().await;
    let addresses = trap.urls();
    let mut wanted = 0;
    for chunk in addresses.chunks(4) {
        let id = server.new_alert(json!({})).await;
        for (number, address) in chunk.iter().enumerate() {
            let kind = ["slack", "discord", "teams", "webhook"][number];
            let body = json!({"type": kind, "webhook_url": address});
            let path = format!("alerts/{id}/destinations/");
            let (status, answer) = server.send("POST", &path, body).await;
            assert_eq!(status, 201, "{address} {answer}");
            wanted += 1;
        }
        let path = format!("alerts/{id}/test-delivery/");
        assert_eq!(server.send("POST", &path, Value::Null).await.0, 202);
    }
    let change = json!({"target_type": "slack", "target_value": trap.urls()[0],
        "send_test_now": true});
    server.new_subscription(change).await;
    let mut config = (*server.context.config).clone();
    config.allow_private_network = false;
    let strict = Server {
        context: Context {
            config: Arc::new(config),
            ..server.context.clone()
        },
        ..server
    };
    for _ in 0..3 {
        for kind in ["subscriptions.deliver", "alerts.send"] {
            for payload in strict.take(kind) {
                let _ = strict.run(kind, payload).await;
            }
        }
    }
    let rows: Vec<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT state, error, delivery_id IS NOT NULL FROM outgoing_messages
         WHERE team_id = $1 AND channel <> 'email'",
    )
    .bind(strict.team.id)
    .fetch_all(&strict.context.postgres)
    .await
    .unwrap();
    assert_eq!(rows.len(), wanted + 1, "{rows:?}");
    assert!(
        rows.iter().any(|row| row.2),
        "the subscription is there too"
    );
    for (state, error, _) in rows {
        assert_eq!(state, "failed");
        assert_eq!(error.as_deref(), Some(app_core::network::PRIVATE));
    }
    assert_eq!(trap.connections(), 0);
}

#[tokio::test]
async fn others_have_no_access() {
    let server = Server::new().await;
    let id = server.new_alert(json!({})).await;
    let (_, subscription) = server
        .send("POST", "subscriptions/", server.subscription(json!({})))
        .await;
    let number = &subscription["id"];
    let (team, other) = (server.team.id.0, server.other.id.0);
    let paths = [
        ("GET", "alerts/".to_owned()),
        ("POST", "alerts/".to_owned()),
        ("GET", format!("alerts/{id}/")),
        ("PATCH", format!("alerts/{id}/")),
        ("POST", format!("alerts/{id}/test-delivery/")),
        ("GET", format!("alerts/{id}/destinations/")),
        ("POST", format!("alerts/{id}/destinations/")),
        ("POST", format!("alerts/{id}/destinations/delete/")),
        ("DELETE", format!("alerts/{id}/")),
        ("GET", "subscriptions/".to_owned()),
        ("POST", "subscriptions/".to_owned()),
        ("GET", format!("subscriptions/{number}/")),
        ("PATCH", format!("subscriptions/{number}/")),
        ("POST", format!("subscriptions/{number}/test-delivery/")),
        ("GET", format!("subscriptions/{number}/deliveries/")),
    ];
    for (method, path) in &paths {
        let body = match (*method, path.contains("destinations/delete")) {
            (_, true) => json!({"destination_ids": []}),
            ("POST", _) if path.ends_with("destinations/") => {
                json!({"type": "slack", "webhook_url": "https://a.example"})
            }
            ("POST" | "PATCH", _) => json!({}),
            _ => Value::Null,
        };
        let here = format!("/api/projects/{team}/{path}");
        let send =
            async |who: &str, path: &str| server.send_as(who, method, path, body.clone()).await.0;
        assert_eq!(send("", &here).await, 401, "{method} {path}");
        assert_eq!(
            send(&other.to_string(), &here).await,
            404,
            "{method} {path}"
        );
        if *method != "GET" {
            assert_eq!(
                send(&format!("{team} readonly"), &here).await,
                403,
                "{method} {path}"
            );
        }
        // Someone with a project of their own cannot reach into this one through it.
        if path.contains(&id) || path.contains(&number.to_string()) {
            let there = format!("/api/projects/{other}/{path}");
            assert_eq!(
                send(&other.to_string(), &there).await,
                404,
                "{method} {path}"
            );
        }
    }
    assert_eq!(
        server
            .send("GET", &format!("alerts/{id}/"), Value::Null)
            .await
            .0,
        200
    );
}

/// A breakdown shows values of events, and anybody can send some.
#[tokio::test]
async fn a_label_with_nul_does_not_silence_an_alert() {
    let mut results = series(&[10, 20, 1]);
    results[0]["label"] = "a\0b".into();
    let server = Server::with(results, true).await;
    let id = server.new_alert(json!({})).await;
    server.check(&id).await;
    let (_, text, _) = server.written().await;
    assert!(text.contains("a\u{fffd}b"), "{text}");
    server.send_all().await;
    assert_eq!(server.mails(), 1);
}

#[tokio::test]
async fn people_whom_the_organisation_keeps_out_get_nothing() {
    let server = Server::new().await;
    let pool = &server.context.postgres;
    let organization = server.team.organization_id;
    let user: i64 = sqlx::query_scalar("INSERT INTO users (email) VALUES ($1) RETURNING id")
        .bind(format!("{}@example.net", Uuid::new_v4()))
        .fetch_one(pool)
        .await
        .unwrap();
    let join = "INSERT INTO organization_members (organization_id, user_id, level)
        VALUES ($1, $2, 1)";
    let join = sqlx::query(join).bind(organization).bind(user);
    join.execute(pool).await.unwrap();
    let uuid: Uuid = sqlx::query_scalar("SELECT uuid FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap();
    for (rule, mails) in [
        ("allowed_domains = '{example.com}'", 0),
        ("allowed_domains = NULL, enforce_2fa = true", 0),
        ("enforce_2fa = false", 1),
    ] {
        let set = async |rule: &str| {
            let set = format!("UPDATE organizations SET {rule} WHERE id = $1");
            let set = sqlx::query(sqlx::AssertSqlSafe(set)).bind(organization);
            set.execute(pool).await.unwrap();
        };
        set("allowed_domains = NULL, enforce_2fa = false").await;
        let id = server.new_alert(json!({"subscribed_users": [uuid]})).await;
        set(rule).await;
        server.check(&id).await;
        server.send_all().await;
        assert_eq!(server.mails(), mails, "{rule}");
    }
}

#[tokio::test]
async fn people_who_left_get_nothing() {
    let server = Server::new().await;
    let pool = &server.context.postgres;
    let user: i64 = sqlx::query_scalar("INSERT INTO users (email) VALUES ($1) RETURNING id")
        .bind(format!("{}@example.com", Uuid::new_v4()))
        .fetch_one(pool)
        .await
        .unwrap();
    let organization = server.team.organization_id;
    sqlx::query(
        "INSERT INTO organization_members (organization_id, user_id, level) VALUES ($1, $2, 1)",
    )
    .bind(organization)
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    let uuid: Uuid = sqlx::query_scalar("SELECT uuid FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap();
    let id = server.new_alert(json!({"subscribed_users": [uuid]})).await;
    server.check(&id).await;
    // The message is written already.
    sqlx::query("DELETE FROM organization_members WHERE user_id = $1")
        .bind(user)
        .execute(pool)
        .await
        .unwrap();
    assert!(server.send_all().await[0].is_ok());
    assert_eq!(server.mails(), 0);
    let (_, alert) = server
        .send("GET", &format!("alerts/{id}/"), Value::Null)
        .await;
    assert_eq!(alert["checks"][0]["deliveries"][0]["status"], "skipped");
}

#[tokio::test]
async fn tests_of_alerts() {
    let server = Server::new().await;
    let nobody = server.new_alert(json!({"subscribed_users": []})).await;
    let path = |id: &str| format!("alerts/{id}/test-delivery/");
    assert_eq!(
        server.send("POST", &path(&nobody), Value::Null).await.0,
        409
    );
    let id = server.new_alert(json!({})).await;
    let (status, test) = server.send("POST", &path(&id), Value::Null).await;
    assert_eq!((status, &test["email_recipient_count"]), (202, &json!(1)));
    assert_eq!(server.written().await.0, "[Test] Alert \"Many views\"");
    server.send_all().await;
    assert_eq!(server.mails(), 1);

    let silent = Server::with(json!([]), false).await;
    let id = silent.new_alert(json!({})).await;
    assert_eq!(silent.send("POST", &path(&id), Value::Null).await.0, 503);
}

#[tokio::test]
async fn unusual_values_can_be_tried_out() {
    let mut data: Vec<i64> = (0..40).map(|n| 100 + n * 7 % 11).collect();
    data.extend([900, 3]);
    let server = Server::with(series(&data), true).await;
    let detector = json!({"type": "zscore"});
    let body = json!({"insight": server.insight, "detector_config": detector});
    let (status, result) = server.send("POST", "alerts/simulate/", body).await;
    assert_eq!(
        (status, &result["triggered_indices"][2]),
        (200, &json!(40)),
        "{result}"
    );
    // The values before the time that was asked for are only used, and not shown.
    let body = json!({"insight": server.insight, "detector_config": detector,
        "date_from": "-10d"});
    let (status, result) = server.send("POST", "alerts/simulate/", body).await;
    assert_eq!(
        (
            status,
            &result["total_points"],
            &result["triggered_indices"]
        ),
        // The same three as above, of which the first two are the ends of the usual range.
        (200, &json!(11), &json!([3, 6, 10])),
        "{result}"
    );
    assert!(result["scores"][0].is_number(), "{result}");
    assert_eq!(result["breakdown_results"], Value::Null);
    let id = server
        .new_alert(json!({"detector_config": detector, "threshold": null}))
        .await;
    server.check(&id).await;
    let (_, alert) = server
        .send("GET", &format!("alerts/{id}/"), Value::Null)
        .await;
    assert_eq!(
        (&alert["state"], &alert["last_value"]),
        (&json!("Firing"), &json!(900.0))
    );
    let bad = json!({"insight": server.insight, "detector_config": {}});
    assert_eq!(server.send("POST", "alerts/simulate/", bad).await.0, 400);
}

impl Server {
    fn subscription(&self, change: Value) -> Value {
        let mut subscription = json!({
            "insight": self.insight, "title": "Weekly views", "target_type": "email",
            "target_value": "a@example.com, b@example.com, A@example.com",
            "frequency": "weekly", "byweekday": ["monday"], "interval": 1,
            "start_date": "2026-01-05T09:00:00Z", "send_test_now": false,
        });
        for (name, value) in change.as_object().unwrap() {
            subscription[name] = value.clone();
        }
        subscription
    }

    async fn new_subscription(&self, change: Value) -> Value {
        let body = self.subscription(change);
        let (status, subscription) = self.send("POST", "subscriptions/", body).await;
        assert_eq!(status, 201, "{subscription}");
        subscription
    }

    async fn new_dashboard(&self, insights: &[i64]) -> i64 {
        let pool = &self.context.postgres;
        let dashboard = "INSERT INTO dashboards (team_id, name) VALUES ($1, 'Main') RETURNING id";
        let dashboard: i64 = sqlx::query_scalar(dashboard)
            .bind(self.team.id)
            .fetch_one(pool)
            .await
            .unwrap();
        for insight in insights {
            sqlx::query("INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id) VALUES ($1, $2, $3)")
                .bind(self.team.id)
                .bind(dashboard)
                .bind(insight)
                .execute(pool)
                .await
                .unwrap();
        }
        dashboard
    }
}

#[tokio::test]
async fn a_report_goes_to_everyone_once() {
    let server = Server::new().await;
    let subscription = server.new_subscription(json!({})).await;
    assert_eq!(subscription["summary"], "sent every week on monday");
    assert_eq!(subscription["target_value"], "a@example.com,b@example.com");
    assert!(server.take("subscriptions.deliver").is_empty());
    let id = subscription["id"].to_string();
    server
        .make_due("subscriptions", "next_delivery_date", &id)
        .await;
    // Two servers look at the same time.
    let look = || server.run("subscriptions.find_due", json!({}));
    let (a, b) = tokio::join!(look(), look());
    a.unwrap();
    b.unwrap();
    look().await.unwrap();
    let mut mine = vec![];
    for payload in server.take("subscriptions.deliver") {
        let delivery = payload["delivery"].as_str().unwrap();
        let owner: i64 = sqlx::query_scalar(
            "SELECT subscription_id FROM subscription_deliveries WHERE id::text = $1",
        )
        .bind(delivery)
        .fetch_one(&server.context.postgres)
        .await
        .unwrap();
        if owner.to_string() == id {
            mine.push(payload);
        }
    }
    assert_eq!(mine.len(), 1);
    for _ in 0..2 {
        server
            .run("subscriptions.deliver", mine[0].clone())
            .await
            .unwrap();
    }
    let (subject, text, _) = server.written().await;
    assert_eq!(subject, "Report: Weekly views");
    assert!(text.contains("2026-12-02  20"), "{text}");
    assert_eq!(server.send_all().await.len(), 2);
    assert_eq!(server.mails(), 2);

    let path = format!("subscriptions/{id}/deliveries/");
    let (_, deliveries) = server.send("GET", &path, Value::Null).await;
    let delivery = &deliveries["results"][0];
    assert_eq!(
        (&delivery["status"], &delivery["trigger_type"]),
        (&json!("completed"), &json!("scheduled"))
    );
    assert_eq!(delivery["recipient_results"][1]["status"], "success");

    // One of them has enough. The link asks first.
    let link = text
        .split("Unsubscribe: ")
        .nth(1)
        .unwrap()
        .trim()
        .to_owned();
    let link = link.strip_prefix("http://localhost:8000").unwrap();
    let (status, page) = server.send_as("", "GET", link, Value::Null).await;
    assert!(status == 200 && page.as_str().unwrap().contains("<form"));
    let form = link.split('?').nth(1).unwrap().to_owned();
    let request = Request::post("/unsubscribe")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(form))
        .unwrap();
    assert_eq!(
        server
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap()
            .status(),
        200
    );
    let (_, rest) = server
        .send("GET", &format!("subscriptions/{id}/"), Value::Null)
        .await;
    assert_eq!(rest["target_value"], "b@example.com");
    assert_eq!(
        server
            .send_as("", "GET", "/unsubscribe?token=enc1:x", Value::Null)
            .await
            .0,
        404
    );
}

/// The numbers of an insight that lost a part in the move from PostHog can be wrong.
#[tokio::test]
async fn messages_say_that_an_insight_is_incomplete() {
    let server = Server::new().await;
    let whole = server.new_insight(server.team.id.0).await;
    let lost = json!([{"path": "properties[0]", "message": "missing"}]);
    sqlx::query("UPDATE insights SET imported_filters = $2 WHERE id = $1")
        .bind(server.insight)
        .bind(json!({"outcome": "kept_only", "lost": lost}))
        .execute(&server.context.postgres)
        .await
        .unwrap();
    const NOTE: &str = "part of this insight was lost in the move from PostHog";
    for (insight, notes) in [(server.insight, 1), (whole, 0)] {
        let id = server.new_alert(json!({"insight": insight})).await;
        server.check(&id).await;
        let (_, text, html) = server.written().await;
        assert!(text.contains("is more than upper threshold"), "{text}");
        assert_eq!(text.matches(NOTE).count(), notes, "{text}");
        assert_eq!(html.matches(NOTE).count(), notes, "{html}");
        let path = format!("alerts/{id}/");
        let (_, alert) = server.send("GET", &path, Value::Null).await;
        let shown = &alert["insight"]["import_loss"];
        assert_eq!(shown, if notes == 1 { &lost } else { &Value::Null });
    }
    // On a dashboard, with one that is complete.
    let dashboard = server.new_dashboard(&[server.insight, whole]).await;
    let change = json!({"insight": null, "dashboard": dashboard});
    let subscription = server.new_subscription(change).await;
    let id = subscription["id"].to_string();
    let made = server
        .send(
            "POST",
            &format!("subscriptions/{id}/test-delivery/"),
            json!({}),
        )
        .await;
    assert!(made.0 < 300, "{made:?}");
    for payload in server.take("subscriptions.deliver") {
        server.run("subscriptions.deliver", payload).await.unwrap();
    }
    let (_, text, _) = server.written().await;
    assert_eq!(text.matches(NOTE).count(), 1, "{text}");
    let path = format!("subscriptions/{id}/deliveries/");
    let (_, deliveries) = server.send("GET", &path, Value::Null).await;
    let shown = &deliveries["results"][0]["content_snapshot"]["insights"];
    assert_eq!(shown[0]["import_loss"], lost, "{deliveries}");
    assert_eq!(shown[1]["import_loss"], Value::Null);
}

/// 9 o'clock in Berlin is 8 in UTC in winter and 7 in summer. One of the two starts is
/// always on the other side of the change.
#[tokio::test]
async fn reports_come_at_the_same_time_of_the_clock_all_year() {
    use chrono::{DateTime, Timelike as _, Utc};
    let server = Server::new().await;
    for start in ["2026-01-05T08:00:00Z", "2026-07-06T07:00:00Z"] {
        let body = json!({"start_date": start, "frequency": "daily", "byweekday": null});
        let id = server.new_subscription(body).await["id"].to_string();
        for _ in 0..2 {
            let next: DateTime<Utc> = sqlx::query_scalar(
                "SELECT next_delivery_date FROM subscriptions WHERE id::text = $1",
            )
            .bind(&id)
            .fetch_one(&server.context.postgres)
            .await
            .unwrap();
            let there = next.with_timezone(&chrono_tz::Europe::Berlin);
            assert_eq!((there.hour(), there.minute()), (9, 0), "{next}");
            // The job that sends one also finds the next one.
            server
                .make_due("subscriptions", "next_delivery_date", &id)
                .await;
            server
                .run("subscriptions.find_due", json!({}))
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn dashboards_go_to_slack() {
    let server = Server::new().await;
    let hook = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&hook)
        .await;
    let second = server.new_insight(server.team.id.0).await;
    let dashboard = server.new_dashboard(&[server.insight, second]).await;
    let secret = format!("{}/services/secret", hook.uri());
    let subscription = server
        .new_subscription(
            json!({"insight": null, "dashboard": dashboard, "title": null,
            "dashboard_export_insights": [second], "target_type": "slack",
            "target_value": secret, "send_test_now": true}),
        )
        .await;
    assert_eq!(
        (
            &subscription["target_value"],
            &subscription["resource_name"]
        ),
        (&json!("127.0.0.1"), &json!("Main"))
    );
    for payload in server.take("subscriptions.deliver") {
        server.run("subscriptions.deliver", payload).await.unwrap();
    }
    server.send_all().await;
    let requests = hook.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let text = requests[0].body_json::<Value>().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        text.starts_with("*Report: Main*") && text.contains("```"),
        "{text}"
    );
    assert_eq!(text.matches("Views &lt;all&gt;>").count(), 1, "{text}");

    // What the API shows can be sent back without losing the address.
    let path = format!("subscriptions/{}/", subscription["id"]);
    let change = json!({"target_type": "slack", "target_value": "127.0.0.1", "title": "New"});
    assert_eq!(server.send("PATCH", &path, change).await.0, 200);
    assert!(server.take("subscriptions.deliver").is_empty());
    let test = format!("{path}test-delivery/");
    assert_eq!(server.send("POST", &test, Value::Null).await.0, 202);
    assert_eq!(server.send("POST", &test, Value::Null).await.0, 409);
    for payload in server.take("subscriptions.deliver") {
        server.run("subscriptions.deliver", payload).await.unwrap();
    }
    server.send_all().await;
    assert_eq!(hook.received_requests().await.unwrap().len(), 2);
    assert_eq!(
        server
            .send("PATCH", &path, json!({"enabled": false}))
            .await
            .0,
        200
    );
    assert_eq!(server.send("POST", &test, Value::Null).await.0, 409);
    assert_eq!(
        server
            .send("PATCH", &path, json!({"deleted": true}))
            .await
            .0,
        200
    );
    let (_, list) = server.send("GET", "subscriptions/", Value::Null).await;
    assert_eq!(list["count"], 0);
}

#[tokio::test]
async fn a_report_goes_to_teams_with_a_message() {
    let server = Server::new().await;
    let hook = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&hook)
        .await;
    let subscription = server
        .new_subscription(json!({"target_type": "teams", "target_value": hook.uri(),
            "message": "  For our Monday  ", "send_test_now": true}))
        .await;
    assert_eq!(
        (&subscription["message"], &subscription["needs_address"]),
        (&json!("For our Monday"), &json!(false))
    );
    for payload in server.take("subscriptions.deliver") {
        server.run("subscriptions.deliver", payload).await.unwrap();
    }
    server.send_all().await;
    let requests = hook.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let body = String::from_utf8_lossy(&requests[0].body).into_owned();
    assert!(body.contains("For our Monday"), "{body}");

    let path = format!("subscriptions/{}/", subscription["id"]);
    let deliveries = |status: &str| format!("{path}deliveries/?status={status}");
    let (_, done) = server
        .send("GET", &deliveries("completed"), Value::Null)
        .await;
    let (_, failed) = server.send("GET", &deliveries("failed"), Value::Null).await;
    assert_eq!((&done["count"], &failed["count"]), (&json!(1), &json!(0)));
    // Deleted by mistake, it comes back without a message.
    for deleted in [true, false] {
        let change = json!({"deleted": deleted, "send_test_now": false});
        assert_eq!(server.send("PATCH", &path, change).await.0, 200);
    }
    assert!(server.take("subscriptions.deliver").is_empty());
    let (_, list) = server.send("GET", "subscriptions/", Value::Null).await;
    assert_eq!(list["count"], 1);
}

#[tokio::test]
async fn bad_subscriptions_are_refused() {
    let server = Server::new().await;
    let foreign = server.new_insight(server.other.id.0).await;
    let dashboard = server.new_dashboard(&[]).await;
    for (change, attr) in [
        (json!({"insight": foreign}), "insight"),
        (json!({"dashboard": dashboard}), "insight"),
        (json!({"insight": null, "dashboard": 0}), "dashboard"),
        (
            json!({"insight": null, "dashboard": dashboard,
                "dashboard_export_insights": [server.insight]}),
            "dashboard_export_insights",
        ),
        (json!({"target_type": "fax"}), "target_type"),
        (json!({"target_value": ""}), "target_value"),
        (json!({"target_value": "a@example.com, b"}), "target_value"),
        (
            json!({"target_type": "slack", "target_value": "#general"}),
            "target_value",
        ),
        (json!({"frequency": "hourly"}), "frequency"),
        (json!({"interval": 0}), "interval"),
        (json!({"byweekday": ["someday"]}), "byweekday"),
        (json!({"until_date": "2026-01-06T00:00:00Z"}), "start_date"),
        (json!({"title": "a".repeat(101)}), "title"),
        (json!({"message": "a".repeat(1001)}), "message"),
        (
            json!({"target_type": "teams", "target_value": "Sales"}),
            "target_value",
        ),
    ] {
        let body = server.subscription(change.clone());
        let (status, error) = server.send("POST", "subscriptions/", body).await;
        assert_eq!(
            (status, &error["attr"]),
            (400, &json!(attr)),
            "{change} {error}"
        );
    }
}

/// With the real queue: the job exists only together with what it is about.
#[tokio::test]
async fn jobs_run_in_the_real_queue() {
    let server = Server::new().await;
    let context = Context {
        jobs: Arc::new(app_jobs::PgQueue(server.context.postgres.clone())),
        ..server.context.clone()
    };
    let router = app_alerts::routes()
        .split_for_parts()
        .0
        .with_state(context.clone());
    let server = Server {
        context,
        router,
        ..server
    };
    let id = server.new_alert(json!({})).await;
    server.check(&id).await;
    let jobs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs j JOIN outgoing_messages m ON m.id::text = j.unique_key
         WHERE j.kind = 'alerts.send' AND m.alert_id::text = $1",
    )
    .bind(&id)
    .fetch_one(&server.context.postgres)
    .await
    .unwrap();
    assert_eq!(jobs, 1);
}

#[tokio::test]
async fn channels_from_posthog_get_nothing_until_they_have_an_address() {
    let server = Server::new().await;
    let pool = &server.context.postgres;
    let made = server
        .new_subscription(json!({"send_test_now": false}))
        .await;
    let id = made["id"].as_i64().unwrap();
    sqlx::query(
        "UPDATE subscriptions SET enabled = false, target_type = 'slack', target_value = '#general', \
             moved_note = 'It went to #general in Slack.' WHERE id = $1",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    let path = format!("subscriptions/{id}/");
    let (_, shown) = server.send("GET", &path, Value::Null).await;
    assert_eq!(
        (&shown["needs_address"], &shown["target_value"]),
        (&json!(true), &json!("#general"))
    );
    let (status, body) = server.send("PATCH", &path, json!({"enabled": true})).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.to_string().contains("#general"), "{body}");
    let hook = MockServer::start().await;
    let start = json!({"target_value": hook.uri(), "enabled": true, "send_test_now": false});
    let (status, shown) = server.send("PATCH", &path, start).await;
    assert_eq!(status, 200, "{shown}");
    assert_eq!(
        (&shown["needs_address"], &shown["moved_note"]),
        (&json!(false), &Value::Null)
    );

    let alert = server.new_alert(json!({"subscribed_users": []})).await;
    let old: String = sqlx::query_scalar(
        "INSERT INTO alert_destinations (alert_id, type, host) VALUES ($1::text::uuid, 'slack', '#alerts') \
         RETURNING id::text",
    )
    .bind(&alert)
    .fetch_one(pool)
    .await
    .unwrap();
    server.check(&alert).await;
    assert!(server.take("alerts.send").is_empty());
    let path = format!("alerts/{alert}/destinations/");
    let (_, list) = server.send("GET", &path, Value::Null).await;
    assert_eq!(
        (&list[0]["needs_address"], &list[0]["webhook_url"]),
        (&json!(true), &json!("#alerts"))
    );
    let body = json!({"type": "slack", "webhook_url": hook.uri(), "replaces": old});
    assert_eq!(server.send("POST", &path, body.clone()).await.0, 201);
    let (_, list) = server.send("GET", &path, Value::Null).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["needs_address"], false);
    // It is gone, so it cannot be replaced again.
    assert_eq!(server.send("POST", &path, body).await.0, 400);
}
