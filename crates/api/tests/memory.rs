//! Small bodies that take much memory once they are read, against the whole server.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use app_core::config::Config;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

/// A line of `/proc/self/status`, in MB.
fn memory(line: &str) -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|own| own.strip_prefix(line)).unwrap();
    let size: usize = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    size / 1024
}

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
        _ => std::env::var(name).ok(),
    })
    .unwrap();
    let stop = CancellationToken::new();
    let server = tokio::spawn(app_api::server::run(config, listener, stop.clone()));
    let http = reqwest::Client::new();
    for _ in 0..300 {
        let answer = http.get(format!("{url}/_ready")).send().await;
        if answer.is_ok_and(|answer| answer.status().is_success()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let mut body = String::from(r#"{"password":["#);
    while body.len() < 64 * 1024 - 16 {
        body.push_str(r#"{"":1},"#);
    }
    body.push_str("0]}");
    let before = memory("VmRSS:");
    let count: usize = std::env::var("BURST").map_or(400, |count| count.parse().unwrap());
    let mut sockets = Vec::new();
    for _ in 0..count {
        let mut socket = TcpStream::connect(address).await.unwrap();
        let head = format!(
            "POST /api/shared/nobody/unlock/ HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\
             content-type: application/json\r\ncontent-length: {}\r\n\r\n",
            body.len()
        );
        // Some may be refused before they are whole.
        let _ = socket.write_all(head.as_bytes()).await;
        let _ = socket.write_all(&body.as_bytes()[..body.len() - 1]).await;
        sockets.push(socket);
    }
    let arrived = memory("VmRSS:");
    let answers = sockets.into_iter().map(|mut socket| {
        tokio::spawn(async move {
            let _ = socket.write_all(b"}").await;
            let mut answer = Vec::new();
            let _ = socket.read_to_end(&mut answer).await;
            String::from_utf8_lossy(&answer).chars().skip(9).take(3).collect::<String>()
        })
    });
    let mut answers: Vec<_> = futures::future::join_all(answers.collect::<Vec<_>>()).await;
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for answer in answers.drain(..) {
        *counts.entry(answer.unwrap()).or_default() += 1;
    }
    let most = memory("VmHWM:");
    println!("before {before} MB, bodies there {arrived} MB, most {most} MB, answers {counts:?}");
    assert!(most - before < 350, "{before} MB grew to {most} MB");
    stop.cancel();
    server.await.unwrap().unwrap();
}
