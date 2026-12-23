//! Our server against the stored answers of PostHog. Runs the whole server in this
//! process, sends the traffic of a snapshot, and compares:
//!
//!     COMPARE="--sections more --only funnel" SNAPSHOT=seed3-5000-more \
//!         cargo test -p app-tests --test differential -- --ignored --nocapture
//!
//! Needs the databases of a lane and python3. KEEP=<file> also saves our answers.
//! With SNAPSHOT= it only collects, to try new questions. SCRIPT= runs a script instead,
//! with the credentials file in REFERENCE_CREDENTIALS, as the reference does.
#![allow(clippy::unwrap_used, clippy::print_stdout)]

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use app_core::config::Config;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn config(data: &Path, url: &str) -> Config {
    Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.into()),
        "DATA_DIR" => Some(data.to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" => Some("true".into()),
        _ => std::env::var(name).ok(),
    })
    .unwrap()
}

/// A new project with an API key, as a credentials file of `diff.py`.
async fn sign_up(url: &str) -> Value {
    let http = Client::new();
    let person = uuid::Uuid::new_v4().simple().to_string();
    let answer = http
        .post(format!("{url}/api/signup/"))
        .header("origin", url)
        .json(&json!({"email": format!("{person}@example.com"),
            "password": "correct horse battery staple 42", "organization_name": "Test"}))
        .send()
        .await
        .unwrap();
    let cookies = answer.headers().get_all("set-cookie").iter();
    let cookies: Vec<_> = cookies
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
    assert_eq!(answer.status(), 201, "{}", answer.text().await.unwrap());
    let projects = http
        .get(format!("{url}/api/projects/"))
        .header("cookie", &cookie);
    let projects: Value = projects.send().await.unwrap().json().await.unwrap();
    let project = &projects["results"][0];
    let key = http
        .post(format!("{url}/api/personal_api_keys/"))
        .header("cookie", &cookie)
        .header("origin", url)
        .json(&json!({"label": "compare", "scopes": ["*"], "scoped_teams": [], "scoped_organizations": []}))
        .send()
        .await
        .unwrap();
    let key: Value = key.json().await.unwrap();
    assert!(key["value"].is_string(), "{key}");
    json!({"base_url": url, "project_id": project["id"], "token": project["api_token"], "api_key": key["value"]})
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "compares with PostHog, by hand"]
async fn answers_like_posthog() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::WARN)
        .try_init();
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stop = CancellationToken::new();
    let mut config = config(folder.path(), &url);
    // The folder is new each time, and the database would miss the log of the last run.
    config.log_name = format!("differential-{}", uuid::Uuid::new_v4());
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    for turn in 0.. {
        let answer = reqwest::get(format!("{url}/_ready")).await;
        if answer.is_ok_and(|answer| answer.status().is_success()) {
            break;
        }
        assert!(turn < 300, "the server is not ready");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let to = folder.path().join("to.json");
    std::fs::write(&to, sign_up(&url).await.to_string()).unwrap();

    let options = std::env::var("COMPARE").unwrap_or_default();
    let options: Vec<String> = options.split_whitespace().map(str::to_owned).collect();
    let snapshot = std::env::var("SNAPSHOT").unwrap_or("seed1-2000".into());
    let ours =
        std::env::var("KEEP").unwrap_or(folder.path().join("ours.json").to_str().unwrap().into());
    let equal = tokio::task::spawn_blocking(move || {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("differential");
        let diff = |arguments: &[&str]| {
            let mut command = Command::new("python3");
            command
                .arg("-I")
                .arg(here.join("diff.py"))
                .args(arguments)
                .args(&options);
            command.status().unwrap().success()
        };
        if let Ok(script) = std::env::var("SCRIPT") {
            let mut command = Command::new("bash");
            command.arg(script).env("REFERENCE_CREDENTIALS", &to);
            return command.status().unwrap().success();
        }
        if snapshot.is_empty() {
            return diff(&["collect", "--to", to.to_str().unwrap(), "-o", &ours]);
        }
        let snapshot = here.join(format!("snapshots/{snapshot}.json.gz"));
        let snapshot = snapshot.to_str().unwrap();
        // Only our app's side: the snapshot says what to send.
        let collected = diff(&[
            "collect",
            "--to",
            to.to_str().unwrap(),
            "-o",
            &ours,
            "--like",
            snapshot,
        ]);
        println!("collected everything: {collected}");
        diff(&["compare", snapshot, &ours])
    })
    .await
    .unwrap();
    stop.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(30), server).await;
    assert!(equal, "the answers differ, see above");
}
