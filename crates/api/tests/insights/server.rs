use std::time::Duration;

use app_core::config::Config;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// Someone who is signed in.
#[derive(Clone)]
pub struct Browser {
    http: Client,
    url: String,
    cookie: String,
}

impl Browser {
    pub async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let url = format!("{}{path}", self.url);
        let request = self.http.request(method.parse().unwrap(), url);
        let request = request
            .header("cookie", &self.cookie)
            .header("origin", &self.url);
        let request = if body.is_null() {
            request
        } else {
            request.json(&body)
        };
        let answer = request.send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or(Value::Null))
    }
}

pub struct Server {
    pub browser: Browser,
    /// The first project of the new user.
    pub project: Value,
    /// A name that no other test uses.
    pub person: String,
    stop: CancellationToken,
    running: JoinHandle<anyhow::Result<()>>,
    _data: tempfile::TempDir,
}

impl Server {
    pub async fn start() -> Self {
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
        let run = app_api::server::run(config.unwrap(), listener, stop.clone());
        let running = tokio::spawn(run);
        let http = Client::new();
        for _ in 0..300 {
            let ready = http.get(format!("{url}/_ready")).send().await;
            if ready.is_ok_and(|answer| answer.status().is_success()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        // Or this person gets the id of the one that other tests expect.
        app_core::testing::seed(&app_core::testing::context()).await;
        let person = uuid::Uuid::new_v4().simple().to_string();
        let signup = json!({"email": format!("{person}@example.com"), "organization_name": "Test",
            "password": "correct horse battery staple 42"});
        let request = http.post(format!("{url}/api/signup/"));
        let answer = request.header("origin", &url).json(&signup).send().await;
        let answer = answer.unwrap();
        assert_eq!(answer.status(), 201);
        let cookies = answer.headers().get_all("set-cookie").iter();
        let cookies = cookies.filter_map(|cookie| cookie.to_str().ok()?.split(';').next());
        let cookie = cookies.collect::<Vec<_>>().join("; ");
        let browser = Browser { http, url, cookie };
        let projects = browser.send("GET", "/api/projects/", Value::Null).await.1;
        Self {
            browser,
            project: projects["results"][0].clone(),
            person,
            stop,
            running,
            _data: data,
        }
    }

    pub async fn stop(self) {
        self.stop.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(30), self.running).await;
        ended.unwrap().unwrap().unwrap();
    }
}
