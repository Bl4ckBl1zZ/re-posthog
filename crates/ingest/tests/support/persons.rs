//! A person store whose calls can be made to fail.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use app_core::persons::{
    GroupChange, ImportReport, ImportedPerson, Person, PersonChange, PersonMode, PersonResult,
    PersonStore, Properties, Room,
};
use async_trait::async_trait;

pub struct FlakyPersons {
    pub inner: Arc<dyn PersonStore>,
    /// Calls that fail, by their name and the id of the team or project.
    pub broken: Mutex<HashSet<(&'static str, i64)>>,
    /// They fail only after they did their work, as when an answer is lost.
    pub works_first: AtomicBool,
    /// Group types get no index.
    pub no_room: AtomicBool,
    /// Everybody is known, though the event wants no person.
    pub upgrades: AtomicBool,
    pub calls: Mutex<HashMap<&'static str, usize>>,
    /// What each call of `apply` found, in bytes. It takes 1,000 of it.
    pub rooms: Mutex<Vec<usize>>,
}

impl FlakyPersons {
    pub fn new(inner: Arc<dyn PersonStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            broken: Mutex::default(),
            works_first: AtomicBool::default(),
            no_room: AtomicBool::default(),
            upgrades: AtomicBool::default(),
            calls: Mutex::default(),
            rooms: Mutex::default(),
        })
    }

    pub fn calls(&self, name: &str) -> usize {
        self.calls.lock().unwrap().get(name).copied().unwrap_or(0)
    }

    async fn call<T>(
        &self,
        name: &'static str,
        id: i64,
        work: impl Future<Output = Result<T, ApiError>>,
    ) -> Result<T, ApiError> {
        *self.calls.lock().unwrap().entry(name).or_default() += 1;
        let is_broken = self.broken.lock().unwrap().contains(&(name, id));
        if is_broken && !self.works_first.load(SeqCst) {
            return Err(ApiError::internal("broken on purpose"));
        }
        let result = work.await;
        if is_broken {
            return Err(ApiError::internal("the answer is lost on purpose"));
        }
        result
    }
}

#[async_trait]
impl PersonStore for FlakyPersons {
    async fn apply(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
    ) -> Result<Vec<PersonResult>, ApiError> {
        let work = self.inner.apply(team, batch, changes);
        let mut results = self.call("apply", team.0, work).await?;
        if self.upgrades.load(SeqCst) {
            for result in &mut results {
                result.mode = PersonMode::ForceUpgrade;
            }
        }
        Ok(results)
    }

    async fn apply_within(
        &self,
        team: TeamId,
        batch: &str,
        changes: Vec<PersonChange>,
        room: &mut Room,
    ) -> Result<Vec<PersonResult>, ApiError> {
        self.rooms.lock().unwrap().push(room.bytes);
        room.bytes -= 1_000;
        self.apply(team, batch, changes).await
    }

    async fn import(&self, _: TeamId, _: Vec<ImportedPerson>) -> Result<ImportReport, ApiError> {
        unimplemented!()
    }

    async fn apply_groups(&self, team: TeamId, changes: Vec<GroupChange>) -> Result<(), ApiError> {
        let work = self.inner.apply_groups(team, changes);
        self.call("apply_groups", team.0, work).await
    }

    async fn group_index(&self, project: ProjectId, kind: &str) -> Result<Option<u8>, ApiError> {
        if self.no_room.load(SeqCst) {
            return self
                .call("group_index", project.0, async { Ok(None) })
                .await;
        }
        let work = self.inner.group_index(project, kind);
        self.call("group_index", project.0, work).await
    }

    async fn group_types(&self, project: ProjectId) -> Result<Vec<(String, u8)>, ApiError> {
        let work = self.inner.group_types(project);
        self.call("group_types", project.0, work).await
    }

    async fn person(&self, team: TeamId, distinct_id: &str) -> Result<Option<Person>, ApiError> {
        let work = self.inner.person(team, distinct_id);
        self.call("person", team.0, work).await
    }

    async fn group_properties(
        &self,
        team: TeamId,
        type_index: u8,
        key: &str,
    ) -> Result<Option<Properties>, ApiError> {
        self.inner.group_properties(team, type_index, key).await
    }
}
