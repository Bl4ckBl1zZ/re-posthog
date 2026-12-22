//! What every module gets at startup.

use std::sync::Arc;

use crate::auth::Authorizer;
use crate::blob::BlobStore;
use crate::clickhouse::ClickHouse;
use crate::config::Config;
use crate::geoip::GeoIp;
use crate::jobs::JobQueue;
use crate::live::LiveEvents;
use crate::log::DurableLog;
use crate::persons::PersonStore;
use crate::query::QueryEngine;
use crate::secrets::Secrets;
use crate::teams::TeamDirectory;

/// Cheap to clone. Handlers get it as axum state.
///
/// Each module has these functions, which the server calls:
/// - `routes() -> OpenApiRouter<Context>` with all its paths. It must not set a
///   fallback: the web app is the only one.
/// - `jobs() -> Vec<Arc<dyn JobHandler>>`
/// - `run(context, stop) -> anyhow::Result<()>` for its background work. Ends soon
///   after `stop`. Ending before, or an error, stops the whole server.
#[derive(Clone)]
pub struct Context {
    pub config: Arc<Config>,
    pub secrets: Secrets,
    pub postgres: sqlx::PgPool,
    pub clickhouse: ClickHouse,
    /// Cannot change anything. For queries that users write or shape.
    pub clickhouse_read: ClickHouse,
    pub log: Arc<dyn DurableLog>,
    pub blobs: Arc<dyn BlobStore>,
    pub auth: Arc<dyn Authorizer>,
    pub teams: Arc<dyn TeamDirectory>,
    pub geoip: Arc<dyn GeoIp>,
    pub persons: Arc<dyn PersonStore>,
    pub jobs: Arc<dyn JobQueue>,
    pub query: Arc<dyn QueryEngine>,
    pub live: LiveEvents,
}
