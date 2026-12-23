//! Finds cohorts that cannot be calculated, for those who move an instance.

use std::sync::Arc;

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::persons::PersonStore;
use app_core::teams::Team;
use app_query::engine::load_target;
use app_query::hogql::{Options, compile};
use sqlx::PgPool;
use uuid::Uuid;

use crate::api::usage;
use crate::plan::{self, Known};

/// A cohort whose criteria cannot be used, or whose last calculation failed. Its page says why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub id: i64,
    /// Keys of the flags that use it, also through other cohorts.
    pub flags: Vec<String>,
    /// Because of a number above 1e308. PostHog cannot calculate it either, and flags that
    /// use it fail there too.
    pub was_broken: bool,
}

/// The broken cohorts of one environment.
pub async fn broken(
    postgres: &PgPool,
    persons: &dyn PersonStore,
    team: TeamId,
) -> Result<Vec<Broken>, ApiError> {
    let team = read(postgres, team).await?;
    let project = team.project_id;
    let known = Known::load(postgres, project).await?;
    let cohorts: Vec<(i64, bool, bool)> = sqlx::query_as(
        "SELECT c.id, c.is_static, k.last_error IS NOT NULL FROM cohorts c
         LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = $2
         WHERE c.project_id = $1 AND c.deleted_at IS NULL ORDER BY c.id",
    )
    .bind(project)
    .bind(team.id)
    .fetch_all(postgres)
    .await?;
    let target = load_target(postgres, persons, Arc::new(team)).await?;
    let is_usable = |id| {
        let made = plan::members(&target, &known, id);
        made.and_then(|(query, _)| compile(&query, &target.environment, &Options::default()))
            .is_ok()
    };
    let mut db = postgres.acquire().await?;
    let mut found = Vec::new();
    for (id, is_static, has_failed) in cohorts {
        if !has_failed && (is_static || is_usable(id)) {
            continue;
        }
        let mut flags = Vec::new();
        for id in [id].into_iter().chain(known.dependents(id)) {
            flags.extend(usage(&mut db, project, id).await?.flag_keys());
        }
        flags.sort();
        flags.dedup();
        found.push(Broken {
            id,
            flags,
            was_broken: known.has_huge_number(id),
        });
    }
    Ok(found)
}

/// What criteria need of an environment. The rest stays empty.
async fn read(postgres: &PgPool, id: TeamId) -> Result<Team, ApiError> {
    type Row = (
        ProjectId,
        String,
        bool,
        bool,
        app_core::json::Document,
        app_core::json::Document,
    );
    let row: Row = sqlx::query_as(
        "SELECT project_id, timezone, week_starts_monday, person_properties_current,
             test_account_filters, settings FROM teams WHERE id = $1",
    )
    .bind(id)
    .fetch_one(postgres)
    .await?;
    Ok(Team {
        id,
        project_id: row.0,
        organization_id: Uuid::nil(),
        api_token: String::new(),
        timezone: row.1,
        week_starts_monday: row.2,
        anonymize_ips: false,
        person_properties_current: row.3,
        person_processing_opt_out: false,
        cookieless_enabled: false,
        drop_events_older_than_seconds: None,
        replay_enabled: false,
        replay_retention_days: 0,
        test_account_filters: row.4.value,
        path_cleaning_filters: serde_json::Value::Null,
        app_urls: Vec::new(),
        settings: row.5.value,
    })
}
