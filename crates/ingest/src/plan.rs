//! What was decided about a prepared batch, on disk before any of it takes effect.
//!
//! After a crash the same batch must come out the same. The log gives the same
//! records, but the rest can be different by then: a team's settings, the window of
//! recent events, and the cookieless visitors, whose counts the batch itself changes.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::ids::{ProjectId, TeamId};
use serde::{Deserialize, Serialize};
use siphasher::sip::SipHasher24;
use tokio::sync::Mutex;

use crate::cookieless::{Ids, Visitor};
use crate::rules::{Rules, Skip};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedTeam {
    pub id: TeamId,
    pub project_id: ProjectId,
    pub rules: Rules,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// By API token. `None`: no team has it.
    pub teams: BTreeMap<String, Option<PlannedTeam>>,
    /// By index in the batch. All other events are stored.
    pub skipped: BTreeMap<usize, Skip>,
    /// By index in the batch: events whose project cannot be looked up. They are set
    /// aside instead of stored.
    #[serde(default)]
    pub parked: BTreeSet<usize>,
    /// By index in the batch.
    pub cookieless: BTreeMap<usize, Ids>,
    /// Their state after the batch.
    pub visitors: Vec<Visitor>,
    /// Normally empty. If the rows are too large for one insert, the index of the first
    /// row of each further insert, added before the insert that ends there.
    #[serde(default)]
    pub splits: Vec<usize>,
    /// The last insert may have been sent, so it must not be split any more. Kept only
    /// for batches that come near the limit.
    #[serde(default)]
    pub is_closed: bool,
}

#[derive(Serialize, Deserialize)]
struct Stored<T> {
    batch: String,
    plan: T,
}

/// One file, which each batch overwrites.
#[derive(Clone)]
pub struct PlanFile {
    path: PathBuf,
    /// A write goes on when its task is dropped. The next one waits for it.
    busy: Arc<Mutex<()>>,
}

impl PlanFile {
    pub fn new(directory: &Path) -> Self {
        static BUSY: std::sync::LazyLock<Arc<Mutex<()>>> = std::sync::LazyLock::new(Arc::default);
        Self {
            path: directory.join("batch"),
            busy: BUSY.clone(),
        }
    }

    /// Returns once it is durable.
    pub async fn save(&self, batch: &str, plan: &Plan) -> std::io::Result<()> {
        let batch = batch.to_owned();
        let json = serde_json::to_vec(&Stored { batch, plan })?;
        self.blocking(move |path| {
            let directory = path.parent().unwrap_or(Path::new("."));
            let is_new = !path.exists();
            std::fs::create_dir_all(directory)?;
            let mut file = std::fs::File::create(path)?;
            file.write_all(&checksum(&json))?;
            file.write_all(&json)?;
            file.sync_all()?;
            if is_new && cfg!(unix) {
                std::fs::File::open(directory)?.sync_all()?;
            }
            Ok(())
        })
        .await
    }

    /// Forgets the last plan, when its batch is finished and before the next is prepared.
    /// After a restore the log can prepare the same range once more, and that batch must
    /// not find decisions from before.
    pub async fn clear(&self) -> std::io::Result<()> {
        self.blocking(|path| {
            if path.exists() {
                std::fs::File::create(path)?;
            }
            Ok(())
        })
        .await
    }

    /// The plan of this batch. `None` if there is none, or only a part of it: then
    /// nothing of the batch has happened yet.
    pub async fn load(&self, batch: &str) -> std::io::Result<Option<Plan>> {
        let last = self.last().await?;
        Ok(last.and_then(|(of, plan)| (of == batch).then_some(plan)))
    }

    /// The plan that was saved last, with its batch.
    pub async fn last(&self) -> std::io::Result<Option<(String, Plan)>> {
        let bytes = self.blocking(|path| std::fs::read(path)).await;
        let bytes = match bytes {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        let Some((sum, json)) = bytes.split_first_chunk::<8>() else {
            return Ok(None);
        };
        if checksum(json) != *sum {
            return Ok(None);
        }
        let stored: Stored<Plan> = serde_json::from_slice(json)?;
        Ok(Some((stored.batch, stored.plan)))
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Path) -> std::io::Result<T> + Send + 'static,
    ) -> std::io::Result<T> {
        let path = self.path.clone();
        let busy = self.busy.clone().lock_owned().await;
        let work = move || {
            let result = work(&path);
            drop(busy);
            result
        };
        let result = tokio::task::spawn_blocking(work).await;
        result.map_err(std::io::Error::other)?
    }
}

fn checksum(bytes: &[u8]) -> [u8; 8] {
    let mut hasher = SipHasher24::new();
    hasher.write(bytes);
    hasher.finish().to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_whole_plan_of_the_same_batch_counts() {
        let directory = tempfile::tempdir().unwrap();
        let file = PlanFile::new(&directory.path().join("new"));
        assert_eq!(file.load("a").await.unwrap(), None);
        let mut plan = Plan::default();
        plan.skipped.insert(3, Skip::Duplicate);
        plan.teams.insert("token".into(), None);
        file.save("a", &plan).await.unwrap();
        assert_eq!(file.load("a").await.unwrap(), Some(plan));
        assert_eq!(file.load("b").await.unwrap(), None);
        assert!(file.last().await.unwrap().is_some_and(|(of, _)| of == "a"));
        let whole = std::fs::read(&file.path).unwrap();
        for length in 0..whole.len() {
            std::fs::write(&file.path, &whole[..length]).unwrap();
            assert_eq!(file.load("a").await.unwrap(), None, "cut at {length}");
        }
    }
}
