//! What the modules of the server need, for a command that runs beside it. The server
//! owns the log and the caches, so here there are none: whoever asks gets an error.

use std::ops::Range;
use std::sync::Arc;

use app_core::auth::{Authorizer, ProjectAccess, Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use app_core::live::LiveEvents;
use app_core::log::{Batch, Consumer, DurableLog, LogError, Offset, Position, Start, Stream};
use app_core::query::{QueryEngine, QueryRequest, QueryResponse};
use app_core::secrets::Secrets;
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use axum::http::HeaderMap;
use bytes::Bytes;

use super::{History, HistoryError, Result};

struct Offline;

fn none<T>() -> Result<T, ApiError> {
    Err(ApiError::Unavailable("not available in a command".into()))
}

fn no_log<T>() -> Result<T, LogError> {
    Err(LogError::Unavailable("not available in a command".into()))
}

#[async_trait]
impl Authorizer for Offline {
    async fn team(&self, _: &HeaderMap, _: TeamId, _: Scope) -> Result<TeamAccess, ApiError> {
        none()
    }

    async fn project(
        &self,
        _: &HeaderMap,
        _: ProjectId,
        _: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        none()
    }

    async fn instance_admin(&self, _: &HeaderMap, _: bool) -> Result<UserId, ApiError> {
        none()
    }

    async fn sdk(&self, _: &HeaderMap, _: Option<&str>, _: Scope) -> Result<TeamAccess, ApiError> {
        none()
    }
}

#[async_trait]
impl TeamDirectory for Offline {
    async fn by_token(&self, _: &str) -> Result<Option<Arc<Team>>, ApiError> {
        none()
    }

    async fn by_id(&self, _: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        none()
    }
}

#[async_trait]
impl QueryEngine for Offline {
    async fn run(&self, _: TeamId, _: QueryRequest) -> Result<QueryResponse, ApiError> {
        none()
    }
}

#[async_trait]
impl DurableLog for Offline {
    fn log_id(&self) -> &'static str {
        "none"
    }

    async fn append(&self, _: Stream, _: Vec<Bytes>) -> Result<Offset, LogError> {
        no_log()
    }

    async fn read(
        &self,
        _: Stream,
        _: Offset,
        _: Option<Offset>,
        _: usize,
    ) -> Result<Batch, LogError> {
        no_log()
    }

    async fn wait_for(&self, _: Stream, _: Offset) -> Result<(), LogError> {
        no_log()
    }

    async fn bounds(&self, _: Stream) -> Result<Range<Offset>, LogError> {
        no_log()
    }

    async fn register(&self, _: Stream, _: Consumer, _: Start) -> Result<Position, LogError> {
        no_log()
    }

    async fn unregister(&self, _: Stream, _: Consumer) -> Result<(), LogError> {
        no_log()
    }

    async fn reset(&self, _: Stream, _: Consumer, _: Start) -> Result<Position, LogError> {
        no_log()
    }

    async fn position(&self, _: Stream, _: Consumer) -> Result<Position, LogError> {
        no_log()
    }

    async fn prepare(&self, _: Stream, _: Consumer, _: Offset) -> Result<String, LogError> {
        no_log()
    }

    async fn commit(&self, _: Stream, _: Consumer, _: Offset) -> Result<(), LogError> {
        no_log()
    }
}

/// With the databases and files of the target.
pub fn context(history: &History<'_>) -> Result<Context> {
    let config = Arc::new(history.target.clone());
    let other = |what: &str| HistoryError::Other(format!("the target's {what} cannot be used"));
    Ok(Context {
        secrets: Secrets::new(&config.secret_key.0).map_err(|_| other("SECRET_KEY"))?,
        postgres: history.postgres.clone(),
        clickhouse: history.clickhouse.clone(),
        clickhouse_read: history.clickhouse.clone(),
        log: Arc::new(Offline),
        blobs: app_replay::blob::open(&config).map_err(|_| other("files"))?,
        auth: Arc::new(Offline),
        teams: Arc::new(Offline),
        geoip: Arc::new(app_ingest::MaxMind::open(None)),
        persons: Arc::new(app_persons::PgPersons::new(history.postgres.clone())),
        jobs: Arc::new(app_jobs::PgQueue(history.postgres.clone())),
        query: Arc::new(Offline),
        live: LiveEvents::default(),
        config,
    })
}
