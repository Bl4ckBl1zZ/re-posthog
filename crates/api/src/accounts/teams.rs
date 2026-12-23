//! `TeamDirectory`: team settings, cached for a few seconds.

use std::sync::Arc;
use std::time::Duration;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::teams::{Team, TeamDirectory};
use async_trait::async_trait;
use moka::future::Cache;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row as _};

/// How long a change made by another process can stay unseen.
const FRESH: Duration = Duration::from_secs(5);
/// Shorter, because ingestion drops the events of a token that is not known.
const UNKNOWN: Duration = Duration::from_secs(1);
/// Longer than any token of ours or PostHog's.
const MAX_TOKEN: usize = 200;

/// `$live` is the view of the teams that nobody has deleted, or all teams.
macro_rules! team_by {
    ($condition:literal) => {
        team_by!("live_teams", $condition)
    };
    ($live:literal, $condition:literal) => {
        concat!(
            "SELECT t.id, t.project_id, live.organization_id, t.api_token, t.timezone,
                t.week_starts_monday, t.anonymize_ips, t.person_properties_current,
                t.person_processing_opt_out, t.cookieless_enabled,
                CASE WHEN isfinite(t.drop_events_older_than)
                    THEN extract(epoch FROM t.drop_events_older_than)::bigint END AS drop_seconds,
                t.replay_enabled, t.replay_retention_days, t.test_account_filters,
                t.path_cleaning_filters, array_remove(t.app_urls, NULL) AS app_urls, t.settings
             FROM teams t JOIN ",
            $live,
            " live ON live.id = t.id WHERE ",
            $condition
        )
    };
}

/// Reads a setting. One that cannot be read, such as a number in JSON that is too
/// large, gets its default: it must not keep the team's events from coming in.
pub fn setting<'r, T>(row: &'r PgRow, id: i64, name: &str, default: T) -> T
where
    T: sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    row.try_get(name).unwrap_or_else(|error| {
        tracing::error!(team = id, %error, "cannot read a setting of a team");
        default
    })
}

fn team(row: &PgRow) -> Result<Team, sqlx::Error> {
    let id = row.try_get("id")?;
    let flag = |name, default| setting(row, id, name, default);
    Ok(Team {
        id: TeamId(id),
        project_id: ProjectId(row.try_get("project_id")?),
        organization_id: row.try_get("organization_id")?,
        api_token: row.try_get("api_token")?,
        timezone: setting(row, id, "timezone", "UTC".into()),
        week_starts_monday: flag("week_starts_monday", false),
        // The careful choice, should it ever be unreadable.
        anonymize_ips: flag("anonymize_ips", true),
        person_properties_current: flag("person_properties_current", true),
        person_processing_opt_out: flag("person_processing_opt_out", false),
        cookieless_enabled: flag("cookieless_enabled", false),
        drop_events_older_than_seconds: setting(row, id, "drop_seconds", None),
        replay_enabled: flag("replay_enabled", false),
        replay_retention_days: setting::<i32>(row, id, "replay_retention_days", 30).unsigned_abs(),
        test_account_filters: setting(row, id, "test_account_filters", json!([])),
        path_cleaning_filters: setting(row, id, "path_cleaning_filters", json!([])),
        app_urls: setting(row, id, "app_urls", vec![]),
        settings: setting(row, id, "settings", json!({})),
    })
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
                .support_invalidation_closures()
                .build(),
            unknown: Cache::builder()
                .weigher(move |key: &K, ()| size(128 + key.weight()))
                .max_capacity(bytes / 4)
                .time_to_live(UNKNOWN)
                .build(),
        }
    }

    /// Requests for the same key at the same time share one query.
    async fn get(
        &self,
        key: K,
        load: impl Future<Output = Result<Option<PgRow>, sqlx::Error>>,
    ) -> Result<Option<Arc<Team>>, ApiError> {
        if self.unknown.contains_key(&key) {
            return Ok(None);
        }
        let load = async {
            let team = load
                .await
                .and_then(|row| row.as_ref().map(team).transpose());
            match team {
                Ok(Some(team)) => Ok(Arc::new(team)),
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

/// Postgres refuses NUL in text. As an error that would be tried again for ever.
fn can_be_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN && !token.contains('\0')
}

pub struct Directory {
    pool: PgPool,
    by_token: Lookup<String>,
    to_store: Lookup<String>,
    by_id: Lookup<i64>,
}

impl Directory {
    /// Uses at most about `bytes` of memory.
    pub fn new(pool: PgPool, bytes: u64) -> Self {
        Self {
            pool,
            by_token: Lookup::new(bytes / 3),
            to_store: Lookup::new(bytes / 3),
            by_id: Lookup::new(bytes / 3),
        }
    }

    /// The same without the tokens at hand.
    pub async fn forget_ids(&self, teams: &[TeamId]) {
        let ids: Vec<i64> = teams.iter().map(|id| id.0).collect();
        // Without asking Postgres, where they are gone if their data is being deleted.
        for lookup in [&self.by_token, &self.to_store] {
            let ids = ids.clone();
            let is_one = move |_: &String, team: &Arc<Team>| ids.contains(&team.id.0);
            // Only fails without the support for it, which these have.
            let _ = lookup.known.invalidate_entries_if(is_one);
        }
        let tokens = sqlx::query_as("SELECT id, api_token FROM teams WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&self.pool)
            .await;
        // Without them, what is known goes by itself after a few seconds.
        let tokens: Vec<(i64, String)> = tokens.unwrap_or_default();
        for id in ids {
            self.forget(id, &[]).await;
        }
        for (id, token) in tokens {
            self.forget(id, &[&token]).await;
        }
    }

    /// After a change in this process, which then shows at once.
    pub async fn forget(&self, id: i64, tokens: &[&str]) {
        self.by_id.forget(&id).await;
        for token in tokens {
            self.by_token.forget(&(*token).to_owned()).await;
            self.to_store.forget(&(*token).to_owned()).await;
        }
    }
}

#[async_trait]
impl TeamDirectory for Directory {
    async fn by_token(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        if !can_be_token(token) {
            return Ok(None);
        }
        let query = sqlx::query(team_by!("t.api_token = $1")).bind(token);
        let load = query.fetch_optional(&self.pool);
        self.by_token.get(token.to_owned(), load).await
    }

    async fn by_token_to_store(&self, token: &str) -> Result<Option<Arc<Team>>, ApiError> {
        if !can_be_token(token) {
            return Ok(None);
        }
        let query = sqlx::query(team_by!(
            "(SELECT t.id, p.organization_id FROM teams t JOIN projects p ON p.id = t.project_id)",
            "t.api_token = $1"
        ));
        let load = query.bind(token).fetch_optional(&self.pool);
        self.to_store.get(token.to_owned(), load).await
    }

    async fn by_id(&self, id: TeamId) -> Result<Option<Arc<Team>>, ApiError> {
        let query = sqlx::query(team_by!("t.id = $1")).bind(id.0);
        self.by_id.get(id.0, query.fetch_optional(&self.pool)).await
    }
}
