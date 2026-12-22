//! Breaks one rule of the contract at a time, to prove that the check finds it.

use std::sync::atomic::{AtomicBool, Ordering};

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::persons::{
    GroupChange, ImportReport, ImportedPerson, MAX_ID_CHARS, MAX_PROPERTIES_BYTES, Person,
    PersonChange, PersonResult, PersonStore, Properties,
};
use app_core::testing::check_person_store_contract;
use async_trait::async_trait;

use super::support::Setup;
use crate::PgPersons;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Break {
    Nothing,
    ForgetsMergedPersons,
    CutsLongSources,
    CutsLongGroupKeys,
    CutsLongGroupTypes,
    HidesTooLarge,
    CutsLargeProperties,
    DropsLargeGroupChanges,
    FailsOnFarTimes,
    FailsOnNulInGroupTypes,
    FailsOnNulInProperties,
    ForgetsBatches,
    SharesBatchesBetweenTeams,
    MatchesResultsByPosition,
    AppliesUnknownEventsAgain,
    ForgetsTheCreator,
}

struct Broken {
    store: PgPersons,
    how: Break,
    pool: sqlx::PgPool,
    last: std::sync::Mutex<Option<(String, Vec<PersonResult>)>>,
    used: AtomicBool,
}

fn cut(text: &str) -> String {
    text.chars().take(MAX_ID_CHARS).collect()
}

fn nul(properties: &Properties) -> bool {
    serde_json::to_string(properties)
        .unwrap()
        .contains("\\u0000")
}

impl Broken {
    fn does(&self, how: Break) -> bool {
        let does = self.how == how;
        self.used.fetch_or(does, Ordering::Relaxed);
        does
    }

    async fn forget(&self, sql: &'static str, team: TeamId) {
        sqlx::query(sql)
            .bind(team)
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

#[async_trait]
impl PersonStore for Broken {
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        mut changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError> {
        if self.does(Break::ForgetsBatches) {
            self.forget("DELETE FROM person_batches WHERE team_id = $1", team)
                .await;
        }
        if self.does(Break::CutsLongSources) {
            for merge in changes
                .iter_mut()
                .filter_map(|change| change.merge.as_mut())
            {
                merge.source = cut(&merge.source);
            }
        }
        if self.does(Break::CutsLargeProperties) {
            for change in &mut changes {
                let small = |text: &str| text.len() < MAX_PROPERTIES_BYTES;
                change
                    .set
                    .retain(|_, value| value.as_str().is_none_or(small));
            }
        }
        if self.does(Break::FailsOnFarTimes)
            && changes
                .iter()
                .any(|change| change.timestamp.timestamp() > 1 << 40)
        {
            return Err(ApiError::internal("timestamp out of range"));
        }
        if self.does(Break::FailsOnNulInProperties) && changes.iter().any(|change| nul(&change.set))
        {
            return Err(ApiError::internal("unsupported Unicode escape sequence"));
        }
        let last = self.last.lock().unwrap().clone();
        if let Some((_, results)) = last.filter(|(last, _)| last == batch) {
            if self.does(Break::SharesBatchesBetweenTeams)
                || self.does(Break::MatchesResultsByPosition)
                    && results.len() == changes.len()
                    && results[0].person_id != results[1].person_id
            {
                return Ok(results);
            }
            if self.does(Break::AppliesUnknownEventsAgain) && changes.len() == 2 {
                self.store
                    .apply(team, "again", vec![changes[0].clone()])
                    .await?;
            }
        }
        let mut results = self.store.apply(team, batch, changes).await?;
        for result in &mut results {
            if self.does(Break::HidesTooLarge) {
                result.too_large = false;
            }
            if self.does(Break::ForgetsTheCreator) {
                let mut properties = Properties::clone(&result.properties);
                properties.remove("$creator_event_uuid");
                result.properties = properties.into();
            }
        }
        *self.last.lock().unwrap() = Some((batch.into(), results.clone()));
        Ok(results)
    }

    async fn import(
        &self,
        team: TeamId,
        persons: Vec<ImportedPerson>,
    ) -> Result<ImportReport, ApiError> {
        if self.does(Break::ForgetsMergedPersons) {
            self.forget("DELETE FROM merged_persons WHERE team_id = $1", team)
                .await;
        }
        self.store.import(team, persons).await
    }

    async fn apply_groups(
        &self,
        team: TeamId,
        mut changes: Vec<GroupChange>,
    ) -> Result<(), ApiError> {
        if self.does(Break::CutsLongGroupKeys) {
            for change in &mut changes {
                change.key = cut(&change.key);
            }
        }
        if self.does(Break::DropsLargeGroupChanges) {
            // The whole call, and not only the change that is too large.
            let is_large = |change: &GroupChange| {
                let size = serde_json::to_string(&change.set).unwrap().len();
                size > MAX_PROPERTIES_BYTES
            };
            if changes.iter().any(is_large) {
                return Ok(());
            }
        }
        self.store.apply_groups(team, changes).await
    }

    async fn group_index(
        &self,
        project: ProjectId,
        group_type: &str,
    ) -> Result<Option<u8>, ApiError> {
        if self.does(Break::FailsOnNulInGroupTypes) && group_type.contains('\0') {
            return Err(ApiError::internal("invalid byte sequence"));
        }
        if self.does(Break::CutsLongGroupTypes) {
            return self.store.group_index(project, &cut(group_type)).await;
        }
        self.store.group_index(project, group_type).await
    }

    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError> {
        self.store.group_types(project).await
    }

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError> {
        self.store.person(team, distinct_id).await
    }

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError> {
        if self.does(Break::CutsLongGroupKeys) {
            return self
                .store
                .group_properties(team, type_index, &cut(key))
                .await;
        }
        self.store.group_properties(team, type_index, key).await
    }
}

async fn passes(how: Break) -> bool {
    let setup = Setup::new().await;
    let teams = setup.teams.clone();
    let broken = std::sync::Arc::new(Broken {
        store: setup.store.clone(),
        how,
        pool: setup.context.postgres.clone(),
        last: std::sync::Mutex::new(None),
        used: AtomicBool::new(false),
    });
    let check = {
        let broken = broken.clone();
        tokio::spawn(async move { check_person_store_contract(&*broken, &teams).await })
    };
    let result = check.await;
    assert!(
        how == Break::Nothing || broken.used.load(Ordering::Relaxed),
        "{how:?} did nothing"
    );
    setup.finish().await;
    result.is_ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_check_finds_each_broken_rule() {
    assert!(passes(Break::Nothing).await);
    let breaks = [
        Break::ForgetsMergedPersons,
        Break::CutsLongSources,
        Break::CutsLongGroupKeys,
        Break::CutsLongGroupTypes,
        Break::HidesTooLarge,
        Break::CutsLargeProperties,
        Break::DropsLargeGroupChanges,
        Break::FailsOnFarTimes,
        Break::FailsOnNulInGroupTypes,
        Break::FailsOnNulInProperties,
        Break::ForgetsBatches,
        Break::SharesBatchesBetweenTeams,
        Break::MatchesResultsByPosition,
        Break::AppliesUnknownEventsAgain,
        Break::ForgetsTheCreator,
    ];
    let runs = breaks.map(|how| async move { (how, passes(how).await) });
    let missed: Vec<_> = futures::future::join_all(runs)
        .await
        .into_iter()
        .filter(|(_, passes)| *passes)
        .collect();
    assert!(missed.is_empty(), "not found: {missed:?}");
}
