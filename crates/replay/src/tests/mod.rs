//! Tests against the lane's databases, with fakes for the other modules.

mod access;
mod crashes;
mod doubled;
mod file_log;
mod files;
mod import;
mod jobs;
mod lists;
mod playback;
mod playlists;
mod races;
mod session;
mod sharing;
mod sizes;
mod storing;
mod views;

use std::sync::Arc;
use std::time::Duration;

use app_core::blob::{BlobError, BlobStore};
use app_core::clickhouse::ClickHouse;
use app_core::context::Context;
use app_core::event::{CapturedReplay, LogRecord};
use app_core::jobs::JobError;
use app_core::log::{Consumer, Stream};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams, MemoryBlobs, MemoryLog, RecordedJobs};
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use crate::consumer::{self, Settings};

pub const FAST: Settings = Settings {
    batch_bytes: 1 << 20,
    wait: Duration::ZERO,
    max_pause: Duration::from_millis(20),
};

/// Two teams that no other test uses.
pub struct Setup {
    pub context: Context,
    pub team: Team,
    pub other: Team,
    pub log: MemoryLog,
    pub blobs: MemoryBlobs,
    pub jobs: RecordedJobs,
}

pub async fn setup() -> Setup {
    setup_with(|_| {}).await
}

pub async fn setup_with(change: impl FnOnce(&mut Team)) -> Setup {
    let mut context = testing::context();
    testing::seed(&context).await;
    let mut team = testing::new_team(&context).await;
    team.settings = with_console_logs();
    change(&mut team);
    let other = testing::new_team(&context).await;
    let teams = FakeTeams(vec![Arc::new(team.clone()), Arc::new(other.clone())]);
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    let (log, blobs, jobs) = <(MemoryLog, MemoryBlobs, RecordedJobs)>::default();
    context.log = Arc::new(file_log::TestLog::in_memory(log.clone()));
    context.blobs = Arc::new(PausingBlobs(blobs.clone()));
    context.jobs = Arc::new(jobs.clone());
    Setup {
        context,
        team,
        other,
        log,
        blobs,
        jobs,
    }
}

/// A new ClickHouse database.
pub struct EmptyDatabase {
    pub clickhouse: ClickHouse,
    main: ClickHouse,
    name: String,
}

impl EmptyDatabase {
    pub async fn create(context: &Context) -> Self {
        let mut config = context.config.clickhouse.clone();
        let name = format!("{}_empty_{}", config.database, Uuid::new_v4().simple());
        let main = context.clickhouse.clone();
        let create = main.statement(format!("CREATE DATABASE {name}"));
        create.execute().await.unwrap();
        config.database.clone_from(&name);
        let clickhouse = ClickHouse::new(config).unwrap();
        app_core::schema::migrate_clickhouse(&context.postgres, &clickhouse)
            .await
            .unwrap();
        Self {
            clickhouse,
            main,
            name,
        }
    }

    pub async fn drop(self) {
        let drop = self.main.statement(format!("DROP DATABASE {}", self.name));
        drop.execute().await.unwrap();
    }
}

pub fn with_console_logs() -> Value {
    json!({"capture_console_log_opt_in": true})
}

/// An upload of `items` from now on by the clock of the server.
pub fn upload(team: &Team, session: &str, items: &Value) -> CapturedReplay {
    raw_upload(team, session, &items.to_string())
}

pub fn raw_upload(team: &Team, session: &str, items: &str) -> CapturedReplay {
    CapturedReplay {
        token: team.api_token.clone(),
        uuid: Uuid::now_v7(),
        distinct_id: "user-1".into(),
        session_id: session.into(),
        window_id: "window-1".into(),
        received_at: Utc::now(),
        sent_at: None,
        snapshot_source: "web".into(),
        library: "web".into(),
        host: None,
        items: RawValue::from_string(items.into()).unwrap(),
    }
}

pub fn new_session() -> String {
    Uuid::now_v7().to_string()
}

pub fn now() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn click(timestamp: i64) -> Value {
    json!({"type": 3, "timestamp": timestamp, "data": {"source": 2, "type": 2, "id": 1}})
}

pub fn meta(timestamp: i64, href: &str) -> Value {
    json!({"type": 4, "timestamp": timestamp, "data": {"href": href, "width": 1, "height": 1}})
}

pub fn console(timestamp: i64, level: &str, text: &str) -> Value {
    json!({"type": 6, "timestamp": timestamp, "data": {"plugin": "rrweb/console@1",
        "payload": {"level": level, "payload": [text]}}})
}

/// What the player should get for an upload without corrections, one line each.
pub fn lines(upload: &CapturedReplay) -> Vec<String> {
    let items: Vec<Box<RawValue>> = serde_json::from_str(upload.items.get()).unwrap();
    let window = json!(upload.window_id);
    items
        .iter()
        .map(|item| format!("[{window},{item}]"))
        .collect()
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: Bytes,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
}

pub async fn request(context: &Context, request: Request<Body>) -> Answer {
    let router = crate::routes().split_for_parts().0;
    let response = router
        .with_state(context.clone())
        .oneshot(request)
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await.unwrap().to_bytes(),
    }
}

/// The rows, without what a later copy replaced.
#[derive(Debug, Deserialize)]
pub struct Row {
    pub session_id: String,
    pub block_id: Uuid,
    pub location: String,
    pub offset: u64,
    pub length: u64,
}

/// Waits before and after each call, as a disk does. Otherwise nothing could stop
/// between writing a file and what comes next.
struct PausingBlobs(MemoryBlobs);

#[async_trait::async_trait]
impl BlobStore for PausingBlobs {
    async fn put(&self, key: &str, data: Bytes) -> Result<(), BlobError> {
        tokio::task::yield_now().await;
        self.0.put(key, data).await?;
        tokio::task::yield_now().await;
        Ok(())
    }

    async fn get(&self, key: &str, range: std::ops::Range<u64>) -> Result<Bytes, BlobError> {
        tokio::task::yield_now().await;
        self.0.get(key, range).await
    }

    async fn size(&self, key: &str) -> Result<u64, BlobError> {
        tokio::task::yield_now().await;
        self.0.size(key).await
    }

    async fn delete(&self, key: &str) -> Result<(), BlobError> {
        tokio::task::yield_now().await;
        self.0.delete(key).await
    }

    async fn list(
        &self,
        prefix: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, BlobError> {
        tokio::task::yield_now().await;
        self.0.list(prefix, after, limit).await
    }
}

impl Setup {
    pub async fn store(&self, uploads: &[CapturedReplay]) {
        self.append(uploads).await;
        self.drain().await;
    }

    pub async fn append(&self, uploads: &[CapturedReplay]) {
        let records = uploads.iter().map(|upload| upload.encode().unwrap());
        self.context
            .log
            .append(Stream::Replay, records.collect())
            .await
            .unwrap();
    }

    /// Runs the consumer until it has done everything.
    pub async fn drain(&self) {
        drain(&self.context, FAST).await;
    }

    /// `path` comes after `/api/projects/<team>/session_recordings`.
    pub async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Answer {
        let auth = format!("Test {}", self.team.id);
        self.call_as(&auth, self.team.id.0, method, path, body)
            .await
    }

    pub async fn call_as(
        &self,
        auth: &str,
        team: i64,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Answer {
        let uri = format!("/api/projects/{team}/session_recordings{path}");
        let mut builder = Request::builder().method(method).uri(uri);
        if !auth.is_empty() {
            builder = builder.header(header::AUTHORIZATION, auth);
        }
        let body = match body {
            Some(body) => {
                builder = builder.header(header::CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        request(&self.context, builder.body(body).unwrap()).await
    }

    pub async fn get(&self, path: &str) -> Value {
        let answer = self.call(Method::GET, path, None).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {:?}", answer.json());
        answer.json()
    }

    /// Ids of the listed recordings.
    pub async fn listed(&self, filters: &str) -> Vec<String> {
        let list = self.get(&format!("?{filters}")).await;
        let results = list["results"].as_array().unwrap();
        results
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Events of a recording, sorted, or nothing if there is none.
    pub async fn played(&self, session: &str) -> Vec<String> {
        let answer = self
            .call(Method::GET, &format!("/{session}/snapshots"), None)
            .await;
        if answer.status == StatusCode::NOT_FOUND {
            return vec![];
        }
        assert_eq!(answer.status, StatusCode::OK);
        sorted_lines(&answer.body)
    }

    pub async fn rows(&self) -> Vec<Row> {
        rows(&self.context, &self.team).await
    }

    /// Loses rows of this team, as with a database from a backup. Repeated, because
    /// ClickHouse can lose one of several deletes, see `remove_rows`.
    pub async fn lose(&self, table: &str, condition: &str) {
        let rows = format!("FROM {table} WHERE team_id = {{team:Int64}} AND {condition}");
        let run = |start: &str| {
            let statement = self.context.clickhouse.statement(format!("{start} {rows}"));
            statement.param("team", self.team.id)
        };
        loop {
            run("DELETE").execute().await.unwrap();
            let left: Vec<Value> = run("SELECT 1 AS left").rows().await.unwrap();
            if left.is_empty() {
                break;
            }
        }
    }

    pub async fn log_count(&self) -> u64 {
        let count = self.context.clickhouse.statement(
            "SELECT count() AS event_count FROM replay_console_logs FINAL WHERE team_id = {team:Int64}",
        );
        let count: Vec<Value> = count.param("team", self.team.id).rows().await.unwrap();
        count[0]["event_count"].as_u64().unwrap()
    }

    /// The files with recordings.
    pub async fn files(&self) -> Vec<String> {
        self.blobs.list("replay/", "", 10_000).await.unwrap()
    }

    /// The hourly job in so many hours, for the files of this test.
    pub async fn erase(&self, hours: i64) {
        self.try_erase(hours, usize::MAX).await.unwrap();
    }

    pub async fn try_erase(&self, hours: i64, bytes: usize) -> Result<(), JobError> {
        let work = crate::files::Work {
            files_per_query: 2,
            bytes,
            only: Some(self.files().await),
        };
        let now = Utc::now() + TimeDelta::hours(hours);
        crate::files::erase(&self.context, &CancellationToken::new(), now, work).await
    }

    /// The other job, in so many days. Returns how many files are suspicious.
    pub async fn clean(&self, days: i64) -> usize {
        let now = Utc::now() + TimeDelta::days(days);
        crate::files::clean(&self.context, &CancellationToken::new(), now, 3)
            .await
            .unwrap()
    }

    /// Every row points to data that is there.
    pub async fn check_files(&self) {
        for row in self.rows().await {
            let range = row.offset..row.offset + row.length;
            let data = self.context.blobs.get(&row.location, range).await.unwrap();
            assert!(!zstd::decode_all(&data[..]).unwrap().is_empty());
        }
    }
}

pub fn sorted_lines(body: &[u8]) -> Vec<String> {
    let text = std::str::from_utf8(body).unwrap();
    assert!(text.is_empty() || text.ends_with('\n'));
    let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
    lines.sort_unstable();
    lines
}

pub async fn drain(context: &Context, settings: Settings) {
    let end = context.log.bounds(Stream::Replay).await.unwrap().end;
    let done = async {
        loop {
            let position = context.log.position(Stream::Replay, Consumer::Ingest).await;
            if position.is_ok_and(|position| position.committed >= end) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    let limited = tokio::time::timeout(Duration::from_secs(60), async {
        tokio::select! {
            () = done => {}
            () = consumer::run(context, settings) => {}
        }
    });
    limited.await.expect("the consumer does not get on");
}

pub async fn rows(context: &Context, team: &Team) -> Vec<Row> {
    let rows = context.clickhouse.statement(
        "SELECT session_id, block_id, location, offset, length \
         FROM replay_blocks FINAL WHERE team_id = {team:Int64} ORDER BY session_id, block_id",
    );
    rows.param("team", team.id).rows().await.unwrap()
}

pub fn time(milliseconds: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(milliseconds).unwrap()
}
