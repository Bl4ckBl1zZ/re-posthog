use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

/// A server on this machine that nothing should reach. It counts connections, since one
/// of them already tells somebody that a port is open.
pub struct Trap {
    port: u16,
    connections: Arc<AtomicU64>,
}

impl Trap {
    /// Answers everything with 200.
    pub async fn new() -> Self {
        Self::answering("HTTP/1.1 200 OK\r\n".into()).await
    }

    /// Sends everybody to another address.
    pub async fn redirecting(to: &str) -> Self {
        Self::answering(format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\n")).await
    }

    async fn answering(head: String) -> Self {
        // Both versions of IP, if the machine has both.
        let listener = match TcpListener::bind("[::]:0").await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind("0.0.0.0:0").await.unwrap(),
        };
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::new(AtomicU64::new(0));
        let count = connections.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                count.fetch_add(1, SeqCst);
                let answer = format!("{head}Content-Length: 4\r\nConnection: close\r\n\r\ntrap");
                tokio::spawn(async move {
                    let mut read = vec![];
                    let mut part = [0; 4096];
                    while !read.windows(4).any(|end| end == b"\r\n\r\n") {
                        match stream.read(&mut part).await {
                            Ok(length @ 1..) => read.extend_from_slice(&part[..length]),
                            _ => return,
                        }
                    }
                    let _ = stream.write_all(answer.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { port, connections }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn connections(&self) -> u64 {
        self.connections.load(SeqCst)
    }

    /// Ways to write its address. The first one is a name, which passes the check of what
    /// is typed in and is found out only when it is looked up.
    pub fn urls(&self) -> Vec<String> {
        let hosts = [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.1",
            "2130706433",
            "0x7f000001",
            "0177.0.0.1",
            "a.example@127.0.0.1",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "[::ffff:7f00:1]",
            "0.0.0.0",
            "[::]",
        ];
        let url = |host| format!("http://{host}:{}/trap", self.port);
        hosts.into_iter().map(url).collect()
    }
}
