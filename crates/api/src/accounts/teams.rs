//! `TeamDirectory`: team settings, cached for a few seconds.

use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use moka::future::Cache;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// How long a change made by another process can stay unseen.
const FRESH: Duration = Duration::from_secs(5);
/// Longer than any token of ours or PostHog's.
const MAX_TOKEN: usize = 200;

macro_rules! team_by {
    ($condition:literal) => {
        concat!(
            "SELECT t.id, t.project_id, p.organization_id, t.api_token, t.timezone,
                t.week_starts_monday, t.anonymize_ips, t.person_properties_current,
                t.person_processing_opt_out, t.cookieless_enabled,
                extract(epoch FROM t.drop_events_older_than)::bigint AS drop_seconds,
                t.replay_enabled, t.replay_retention_days, t.test_account_filters,
                t.path_cleaning_filters, t.app_urls, t.settings
             FROM teams t JOIN projects p ON p.id = t.project_id WHERE ",
            $condition
        )
    };
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    project_id: i64,
    organization_id: Uuid,
    api_token: String,
    timezone: String,
    week_starts_monday: bool,
    anonymize_ips: bool,
    person_properties_current: bool,
    person_processing_opt_out: bool,
    cookieless_enabled: bool,
    drop_seconds: Option<i64>,
    replay_enabled: bool,
    replay_retention_days: i32,
    test_account_filters: Value,
    path_cleaning_filters: Value,
    app_urls: Vec<String>,
    settings: Value,
}

impl From<Row> for Team {
    fn from(row: Row) -> Self {
        Self {
            id: TeamId(row.id),
            project_id: ProjectId(row.project_id),
            organization_id: row.organization_id,
            api_token: row.api_token,
            timezone: row.timezone,
            week_starts_monday: row.week_starts_monday,
            anonymize_ips: row.anonymize_ips,
            person_properties_current: row.person_properties_current,
            person_processing_opt_out: row.person_processing_opt_out,
            cookieless_enabled: row.cookieless_enabled,
            drop_events_older_than_seconds: row.drop_seconds,
            replay_enabled: row.replay_enabled,
            replay_retention_days: row.replay_retention_days.unsigned_abs(),
            test_account_filters: row.test_account_filters,
            path_cleaning_filters: row.path_cleaning_filters,
            app_urls: row.app_urls,
            settings: row.settings,
        }
    }
}

/// Unknown keys are kept apart, so that made-up tokens cannot push out real ones.
struct Lookup<K> {
    known: Cache<K, Arc<Team>>,
    unknown: Cache<K, ()>,
}

/// Why a load gave no team.
enum Missing {
    Unknown,
    Failed,
}

/// Bytes that a key takes, apart from its entry in the cache.
trait Weight {
    fn weight(&self) -> usize;
}

impl Weight for String {
    fn weight(&self) -> usize {
        self.len()
    }
}

impl Weight for i64 {
    fn weight(&self) -> usize {
        0
    }
}

/// About what a team takes in memory. JSON values take more than their text.
fn team_weight(team: &Team) -> usize {
    let json = [
        &team.settings,
        &team.test_account_filters,
        &team.path_cleaning_filters,
    ];
    let json: usize = json.iter().map(|value| 4 * value.to_string().len()).sum();
    let urls: usize = team.app_urls.iter().map(|url| 24 + url.len()).sum();
    512 + json + urls
}

impl<K: std::hash::Hash + Eq + Send + Sync + Clone + Weight + 'static> Lookup<K> {
    fn new(bytes: u64) -> Self {
        let size = |bytes: usize| u32::try_from(bytes).unwrap_or(u32::MAX);
        Self {
            known: Cache::builder()
                .weigher(move |key: &K, team: &Arc<Team>| size(key.weight() + team_weight(team)))
                .max_capacity(bytes / 4 * 3)
                .time_to_live(FRESH)
                .build(),
            unknown: Cache::builder()
                .weigher(move |key: &K, ()| size(128 + key.weight()))
                .max_capacity(bytes / 4)
                .time_to_live(FRESH)
                .build(),
        }
    }

    /// Requests for the same key at the same time share one query.
    async fn get(
        &self,
        key: K,
        load: impl Future<Output = Result<Option<Row>, sqlx::Error>>,
    ) -> Result<Option<Arc<Team>>, ApiError> {
        if self.unknown.contains_key(&key) {
            return Ok(None);
        }
        let load = async {
            match load.await {
                Ok(Some(row)) => Ok(Arc::new(row.into())),
                Ok(None) => Err(Missing::Unknown),
                Err(error) => {
                    tracing::warn!(%error, "cannot look up a team");
                    Err(Missing::Failed)
                }
            }
        };
        match self.known.try_get_with(key.clone(), load).await {
            Ok(team) => Ok(Some(team)),
            Err(missing) if matches!(*missing, Missing::Unknown) => {
                self.unknown.insert(key, ()).await;
                Ok(None)
            }
            Err(_) => Err(ApiError::Unavailable(
                "The database is not available.".into(),
            )),
        }
    }

    async fn forget(&self, key: &K) {
        self.known.invalidate(key).await;
        self.unknown.invalidate(key).await;
    }
}

pub struct Directory {
    pool: PgPool,
    by_token: Lookup<String>,
    by_id: Lookup<i64>,
}

impl Directory {
    /// Uses at most about `bytes` of memory.
    pub fn new(pool: PgPool, bytes: u64) -> Self {
        Self {
            pool,
            by_token: Lookup::new(bytes / 2),
            by_id: Lookup::new(bytes / 2),
        }
    }

    /// After a change in this process, which then shows at once.
    pub async fn forget(&self, id: i64, tokens: &[&str]) {
        self.by_id.forget(&id).await;
        for token in tokens {
            self.by_token.forget(&(*token).to_owned()).await;
        }
    }
}

#[async_trait]
impl TeamDirectory for Directory {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        // Postgres refuses NUL in text. As an error that would be tried again
        // for ever.
        if token.is_empty() || token.len() > MAX_TOKEN || token.contains('\0') {
            return Ok(None);
        }
        let query = sqlx::query_as(team_by!("t.api_token = $1")).bind(token);
        let load = query.fetch_optional(&self.pool);
        self.by_token.get(token.to_owned(), load).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        let query = sqlx::query_as(team_by!("t.id = $1")).bind(id.0);
        self.by_id.get(id.0, query.fetch_optional(&self.pool)).await
    }
}
