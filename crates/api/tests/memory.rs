//! Small bodies that take much memory once they are read, against the whole server.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use app_core::config::Config;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// A line of `/proc/self/status`, in MB.
fn memory(line: &str) -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status
        .lines()
        .find_map(|own| own.strip_prefix(line))
        .unwrap();
    let size: usize = line.split_whitespace().next().unwrap().parse().unwrap();
    size / 1024
}

/// Requests of strangers that are sent up to their last byte, and then all end at once.
async fn flood(
    address: SocketAddr,
    head: &str,
    body: &str,
    count: usize,
) -> BTreeMap<String, usize> {
    let head = format!(
        "{head}\r\nhost: x\r\nconnection: close\r\ncontent-type: application/json\r\n\
         content-length: {}\r\n\r\n",
        body.len()
    );
    let (start, end) = body.split_at(body.len() - 1);
    let mut sockets = Vec::new();
    for _ in 0..count {
        // Both ends are in this process, so each takes two of the files that it may open.
        let mut socket = TcpStream::connect(address).await.unwrap();
        // Some may be refused before they are whole.
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(start.as_bytes()).await;
        sockets.push(socket);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut answers = tokio::task::JoinSet::new();
    for mut socket in sockets {
        let end = end.to_owned();
        answers.spawn(async move {
            let _ = socket.write_all(end.as_bytes()).await;
            let mut answer = Vec::new();
            let _ = socket.read_to_end(&mut answer).await;
            let answer = String::from_utf8_lossy(&answer).to_lowercase();
            let status = answer.get(9..12).unwrap_or("none").to_owned();
            assert!(
                status != "503" || answer.contains("\r\nretry-after: "),
                "{answer}"
            );
            status
        });
    }
    let mut counts = BTreeMap::new();
    while let Some(status) = answers.join_next().await {
        *counts.entry(status.unwrap()).or_default() += 1;
    }
    counts
}

/// 64 KB of the smallest values take 6 MB once they are read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn many_tiny_values_of_strangers() {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}");
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.clone()),
        "DATA_DIR" | "LOG_NAME" => Some(data.path().to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
        _ => std::env::var(name).ok(),
    })
    .unwrap();
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    let http = reqwest::Client::new();
    let mut is_ready = false;
    for _ in 0..300 {
        let answer = http.get(format!("{url}/_ready")).send().await;
        is_ready = answer.is_ok_and(|answer| answer.status().is_success());
        if is_ready {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(is_ready);
    // Otherwise the person here gets the id 1, which other tests expect to be theirs.
    app_core::testing::seed(&app_core::testing::context()).await;

    // A member, who works while strangers do that.
    let person = uuid::Uuid::new_v4().simple().to_string();
    let signup = http
        .post(format!("{url}/api/signup/"))
        .header("origin", &url);
    let signup = signup.json(&json!({"email": format!("{person}@example.com"),
        "password": "correct horse battery staple 42", "organization_name": person}));
    let answer = signup.send().await.unwrap();
    assert_eq!(answer.status(), 201);
    let cookies = answer.headers().get_all("set-cookie").iter();
    let cookies = cookies.map(|cookie| cookie.to_str().unwrap().split(';').next().unwrap());
    let cookie = cookies.collect::<Vec<_>>().join("; ");
    let projects = http
        .get(format!("{url}/api/projects/"))
        .header("cookie", &cookie);
    let projects: Value = projects.send().await.unwrap().json().await.unwrap();
    let insights = format!(
        "{url}/api/projects/{}/insights/",
        projects["results"][0]["id"]
    );
    let save = async || {
        // Larger than most: 40 filters.
        let filter = json!({"key": "$browser", "value": ["Firefox"], "type": "event"});
        let query = json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery",
            "series": [], "properties": vec![filter; 40]}});
        let request = http
            .post(&insights)
            .header("cookie", &cookie)
            .header("origin", &url);
        let request = request.json(&json!({"name": "Mine", "query": query}));
        request.send().await.unwrap().status().as_u16()
    };
    assert_eq!(save().await, 201);

    let list = r#"{"":1},"#.repeat(64 * 1024 / 7 - 8);
    let password = format!(r#"{{"password":[{list}0]}}"#);
    let insight = format!(r#"{{"name":"x","query":[{list}0]}}"#);
    let key = "authorization: Bearer phx_nobody";
    let count: usize = std::env::var("BURST").map_or(200, |count| count.parse().unwrap());
    let before = memory("VmRSS:");
    for (head, body) in [
        (
            "POST /api/shared/nobody/unlock/ HTTP/1.1".to_owned(),
            &password,
        ),
        ("POST /api/login/ HTTP/1.1".to_owned(), &password),
        (
            format!("POST /api/projects/1/insights/ HTTP/1.1\r\n{key}"),
            &insight,
        ),
        (
            "POST /api/projects/1/insights/ HTTP/1.1".to_owned(),
            &insight,
        ),
    ] {
        let mut mine = BTreeMap::<u16, usize>::new();
        let mut slowest = Duration::ZERO;
        let mut flood = std::pin::pin!(flood(address, &head, body, count));
        let answers = loop {
            let start = Instant::now();
            tokio::select! {
                answers = &mut flood => break answers,
                status = save() => {
                    *mine.entry(status).or_default() += 1;
                    slowest = slowest.max(start.elapsed());
                }
            }
        };
        let most = memory("VmHWM:");
        println!(
            "{count} at once, {}: {before} MB before, {most} MB at most, answers {answers:?}; \
             a member meanwhile: {mine:?}, slowest {} ms",
            &head[5..head.find(" HTTP").unwrap()],
            slowest.as_millis()
        );
        assert!(most - before < 200, "{before} MB grew to {most} MB");
        assert!(mine.keys().all(|status| *status == 201), "{mine:?}");
    }
    assert_eq!(save().await, 201);
    stop.cancel();
    server.await.unwrap().unwrap();
}
