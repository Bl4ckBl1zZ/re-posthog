//! What was decided about a prepared batch, on disk before any of it takes effect.
//!
//! After a crash the same batch must come out the same. The log gives the same
//! records, but the rest can be different by then: a team's settings, the window of
//! recent events, and the cookieless visitors, whose counts the batch itself changes.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::ids::{ProjectId, TeamId};
use app_core::log::Offset;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use siphasher::sip::SipHasher24;
use tokio::sync::Mutex;

use crate::cookieless::{Ids, Visitor};
use crate::files;
use crate::retry::json_cause;
use crate::rules::{Rules, Skip};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedTeam {
    pub id: TeamId,
    pub project_id: ProjectId,
    pub rules: Rules,
}

/// Events have their offset as the key: a record that becomes unreadable before the
/// batch is done again must not move what was decided about the others.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// By API token. `None`: no team has it.
    pub teams: BTreeMap<String, Option<PlannedTeam>>,
    /// All other events are stored, parked or wait.
    pub skipped: BTreeMap<Offset, Skip>,
    /// Events whose project keeps failing. They are set aside instead of stored.
    pub parked: BTreeSet<Offset>,
    /// Exceptions that are set aside until their source maps are loaded. Plans from before
    /// there were any have none.
    #[serde(default)]
    pub waiting: BTreeSet<Offset>,
    pub cookieless: BTreeMap<Offset, Ids>,
    /// Their state after the batch.
    pub visitors: Vec<Visitor>,
    /// Normally empty. If the rows are too large for one insert, the first event of each
    /// further insert, added before the insert that ends there.
    pub splits: Vec<Offset>,
    /// The last insert may have been sent, so it must not be split any more. Kept only
    /// for batches that come near the limit.
    pub is_closed: bool,
    /// Random, and part of the tokens of those inserts. If the batch is decided about
    /// again, they have other rows, which must not pass for a repeat of these.
    pub nonce: u32,
    /// The date of what has no time of its own.
    pub decided_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize)]
struct Stored<T> {
    batch: String,
    plan: T,
}

/// How often a batch was found unfinished.
#[derive(Serialize, Deserialize)]
struct Repeats {
    batch: String,
    count: u32,
}

/// One file, which each batch replaces. Another one beside it counts the repeats of a batch.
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

    /// Returns once it is durable. Until then the one before is still there: parts of the
    /// batch can be stored already, and then its decisions are needed.
    pub async fn save(&self, batch: &str, plan: &Plan) -> std::io::Result<()> {
        let batch = batch.to_owned();
        let json = serde_json::to_vec(&Stored { batch, plan })?;
        self.blocking(move |path| files::write(path, &[&checksum(&json), &json]))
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

    /// The plan of this batch. `None` if there is none: then nothing of the batch
    /// has happened yet.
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
        if bytes.is_empty() {
            return Ok(None);
        }
        // Both can only come from outside: a disk that loses data, or another version.
        let whole = bytes.split_first_chunk::<8>();
        let Some((_, json)) = whole.filter(|(sum, json)| checksum(json) == **sum) else {
            tracing::error!("the plan of the last batch is damaged, so it is decided again");
            return Ok(None);
        };
        match serde_json::from_slice::<Stored<Plan>>(json) {
            Ok(stored) => Ok(Some((stored.batch, stored.plan))),
            Err(error) => {
                let cause = json_cause(&error);
                tracing::error!(cause, "the plan of the last batch cannot be used");
                Ok(None)
            }
        }
    }

    /// Counts that this batch is begun again after a restart, before anything is done for it.
    /// Returns how often that was, with this time. A damaged file counts as none.
    pub async fn count_repeat(&self, batch: &str) -> std::io::Result<u32> {
        let batch = batch.to_owned();
        self.blocking(move |path| {
            let path = path.with_file_name("repeats");
            let last = std::fs::read(&path).ok();
            let last = last.and_then(|json| serde_json::from_slice::<Repeats>(&json).ok());
            let last = last.filter(|last| last.batch == batch);
            let count = last.map_or(0, |last| last.count).saturating_add(1);
            let json = serde_json::to_vec(&Repeats { batch, count })?;
            files::write(&path, &[&json])?;
            Ok(count)
        })
        .await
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
    async fn repeats_of_the_same_batch_are_counted() {
        let directory = tempfile::tempdir().unwrap();
        let file = PlanFile::new(&directory.path().join("new"));
        file.save("a", &Plan::default()).await.unwrap();
        for expected in 1..4 {
            // By another process each time.
            let file = PlanFile::new(&directory.path().join("new"));
            assert_eq!(file.count_repeat("a").await.unwrap(), expected);
        }
        assert_eq!(file.count_repeat("b").await.unwrap(), 1);
        assert_eq!(file.count_repeat("a").await.unwrap(), 1);
        let path = directory.path().join("new").join("repeats");
        std::fs::write(path, "{\"batch\":\"a").unwrap();
        assert_eq!(file.count_repeat("a").await.unwrap(), 1);
        assert_eq!(file.load("a").await.unwrap(), Some(Plan::default()));
    }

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
        // The process can die in the middle of saving it again, when parts of the batch
        // are stored already. So the old one must stay as it is until the new one is
        // complete.
        let mut old = std::fs::File::open(&file.path).unwrap();
        file.save("a", &Plan::default()).await.unwrap();
        let mut still = vec![];
        std::io::Read::read_to_end(&mut old, &mut still).unwrap();
        assert_eq!(still, whole, "written over in place");
        // Cut off by a crash.
        std::fs::write(file.path.with_extension("new"), "x").unwrap();
        assert_eq!(file.load("a").await.unwrap(), Some(Plan::default()));
        // Of a version whose exceptions did not wait yet.
        let mut old = serde_json::to_value(Plan::default()).unwrap();
        assert!(old.as_object_mut().unwrap().remove("waiting").is_some());
        assert_eq!(
            serde_json::from_value::<Plan>(old).unwrap(),
            Plan::default()
        );
        file.save("a", &Plan::default()).await.unwrap();
        for length in 0..whole.len() {
            std::fs::write(&file.path, &whole[..length]).unwrap();
            assert_eq!(file.load("a").await.unwrap(), None, "cut at {length}");
        }
    }
}
