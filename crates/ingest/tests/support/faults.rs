//! A proxy in front of ClickHouse that makes its inserts fail in the usual ways.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// Nothing is stored.
    Unavailable,
    /// ClickHouse's own error, such as 252 for too many parts. Nothing is stored.
    Error(u32),
    /// Everything is stored, but the answer gets lost.
    NoAnswer,
    /// Only the rows of the first of the month's days are stored, then it fails.
    /// ClickHouse stores each partition on its own, so this happens.
    Partial {
        month: u32,
    },
    Slow(Duration),
    /// Nothing goes wrong.
    None,
}

#[derive(Clone)]
struct Proxy {
    target: String,
    http: reqwest::Client,
    /// One for each insert into events. After that all is well.
    faults: Arc<Mutex<VecDeque<Fault>>>,
}

pub struct Faults {
    pub url: String,
    faults: Arc<Mutex<VecDeque<Fault>>>,
}

impl Faults {
    pub async fn start(target: &str, faults: impl IntoIterator<Item = Fault>) -> Self {
        let faults = Arc::new(Mutex::new(faults.into_iter().collect()));
        let proxy = Proxy {
            target: target.into(),
            http: reqwest::Client::new(),
            faults: faults.clone(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(forward).with_state(proxy);
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { url, faults }
    }

    pub fn left(&self) -> usize {
        self.faults.lock().unwrap().len()
    }
}

async fn forward(State(proxy): State<Proxy>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let url = format!(
        "{}/?{}",
        proxy.target,
        parts.uri.query().unwrap_or_default()
    );
    let mut url: reqwest::Url = url.parse().unwrap();
    let is_insert = url
        .query_pairs()
        .any(|(k, v)| k == "query" && v.contains("INTO events ("));
    let fault = if is_insert {
        proxy.faults.lock().unwrap().pop_front()
    } else {
        None
    };
    let error = |code: u32| {
        let headers = [("X-ClickHouse-Exception-Code", code.to_string())];
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            headers,
            "made up by the test",
        )
            .into_response()
    };
    match &fault {
        Some(Fault::Unavailable) => return StatusCode::BAD_GATEWAY.into_response(),
        Some(Fault::Error(code)) => return error(*code),
        Some(Fault::Slow(time)) => tokio::time::sleep(*time).await,
        Some(Fault::Partial { month }) => {
            let query = |(key, value): (std::borrow::Cow<'_, str>, std::borrow::Cow<'_, str>)| {
                let value = if key == "query" {
                    only(&value, *month)
                } else {
                    value.into()
                };
                (key.into_owned(), value)
            };
            let query: Vec<_> = url.query_pairs().map(query).collect();
            url.query_pairs_mut().clear().extend_pairs(query);
        }
        Some(Fault::NoAnswer | Fault::None) | None => {}
    }
    let mut request = proxy.http.post(url).body(body);
    for name in ["X-ClickHouse-User", "X-ClickHouse-Key"] {
        request = request.header(name, parts.headers.get(name).unwrap());
    }
    let answer = request.send().await.unwrap();
    let (status, headers) = (answer.status(), answer.headers().clone());
    let body = answer.bytes().await.unwrap();
    match fault {
        Some(Fault::NoAnswer) => {
            assert!(status.is_success(), "{body:?}");
            StatusCode::GATEWAY_TIMEOUT.into_response()
        }
        Some(Fault::Partial { .. }) => {
            assert!(status.is_success(), "{body:?}");
            error(243)
        }
        _ => {
            let mut response = Response::new(Body::from(body));
            *response.status_mut() = status;
            if let Some(code) = headers.get("X-ClickHouse-Exception-Code") {
                response
                    .headers_mut()
                    .insert("X-ClickHouse-Exception-Code", code.clone());
            }
            response
        }
    }
}

/// The same insert, but only for the rows of one month.
fn only(sql: &str, month: u32) -> String {
    const TYPES: &str = "team_id Int64, uuid UUID, event String, distinct_id String, \
        timestamp DateTime64(6, \\'UTC\\'), created_at DateTime64(6, \\'UTC\\'), \
        properties String, elements_chain String, person_id UUID, \
        person_created_at DateTime64(3, \\'UTC\\'), person_properties String, \
        person_mode Enum8(\\'full\\' = 0, \\'propertyless\\' = 1, \\'force_upgrade\\' = 2), \
        group_0 String, group_1 String, group_2 String, group_3 String, group_4 String, \
        session_id String, historical_migration Bool, version UInt64";
    let (insert, format) = sql.split_once(" FORMAT ").unwrap();
    format!(
        "{insert} SELECT * FROM input('{TYPES}') WHERE toYYYYMM(timestamp) = {month} FORMAT {format}"
    )
}
