//! Loads source maps while events go on. Projects take turns, so that one with many slow
//! servers does not hold up the others.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use app_core::ids::TeamId;

use crate::stack::ScriptRef;
use crate::symbols::Symbols;

/// Projects whose maps are loaded at the same time, one map each.
const WORKERS: usize = 8;
/// Of one project. What does not fit is asked for again by its exceptions.
const MOST_WANTED: usize = 1000;

#[derive(Default)]
struct Turns {
    /// Projects with something to load that nobody works on.
    next: VecDeque<TeamId>,
    wanted: HashMap<TeamId, VecDeque<ScriptRef>>,
    /// Also the ones that are loaded right now.
    known: HashMap<TeamId, HashSet<ScriptRef>>,
    workers: usize,
}

impl Turns {
    fn add(&mut self, team: TeamId, scripts: impl Iterator<Item = ScriptRef>) {
        let known = self.known.entry(team).or_default();
        let is_new = known.is_empty();
        for script in scripts {
            if known.len() < MOST_WANTED && known.insert(script.clone()) {
                self.wanted.entry(team).or_default().push_back(script);
            }
        }
        match known.is_empty() {
            true => drop(self.known.remove(&team)),
            false if is_new => self.next.push_back(team),
            false => {}
        }
    }

    fn take(&mut self) -> Option<(TeamId, ScriptRef)> {
        let team = self.next.pop_front()?;
        let script = self.wanted.get_mut(&team)?.pop_front()?;
        Some((team, script))
    }

    /// It is the turn of the others now.
    fn done(&mut self, team: TeamId, script: &ScriptRef) {
        if let Some(known) = self.known.get_mut(&team) {
            known.remove(script);
            if known.is_empty() {
                self.known.remove(&team);
                self.wanted.remove(&team);
            } else {
                self.next.push_back(team);
            }
        }
    }
}

#[derive(Clone)]
pub struct Loader {
    symbols: Arc<Symbols>,
    turns: Arc<Mutex<Turns>>,
}

impl Loader {
    pub fn new(symbols: Arc<Symbols>) -> Self {
        Self {
            symbols,
            turns: Arc::default(),
        }
    }

    fn turns(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether something of this project is still to be loaded.
    pub fn is_busy(&self, team: TeamId) -> bool {
        self.turns().known.contains_key(&team)
    }

    /// Returns at once.
    pub fn load(&self, team: TeamId, scripts: impl Iterator<Item = ScriptRef>) {
        let more = {
            let mut turns = self.turns();
            turns.add(team, scripts);
            let more = turns.next.len().min(WORKERS - turns.workers);
            turns.workers += more;
            more
        };
        for _ in 0..more {
            let loader = self.clone();
            tokio::spawn(async move { loader.work().await });
        }
    }

    async fn work(self) {
        loop {
            let (team, script) = {
                let mut turns = self.turns();
                let Some(next) = turns.take() else {
                    turns.workers -= 1;
                    return;
                };
                next
            };
            // Also after a panic the others go on.
            let (symbols, scripts) = (self.symbols.clone(), [script.clone()]);
            let load = async move { symbols.load(team, &scripts, true).await.map(drop) };
            match tokio::spawn(load).await {
                Ok(Ok(())) => {}
                // The exceptions that wait ask again.
                Ok(Err(error)) => tracing::warn!(%error, "a source map cannot be loaded now"),
                Err(error) => tracing::error!(%error, "loading a source map ended badly"),
            }
            self.turns().done(team, &script);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(n: u32) -> ScriptRef {
        ScriptRef {
            chunk_id: Some(n.to_string()),
            url: None,
            line: 1,
            column: 1,
        }
    }

    #[test]
    fn projects_take_turns() {
        let mut turns = Turns::default();
        let (a, b) = (TeamId(1), TeamId(2));
        turns.add(a, (0..3).map(script));
        turns.add(b, (7..8).map(script));
        // Asked for again.
        turns.add(a, (0..3).map(script));
        let first = turns.take().unwrap();
        assert_eq!(first, (a, script(0)));
        assert_eq!(turns.take().unwrap(), (b, script(7)));
        // One at a time of each project.
        assert!(turns.take().is_none());
        turns.done(a, &script(0));
        assert_eq!(turns.take().unwrap(), (a, script(1)));
        turns.done(b, &script(7));
        assert!(!turns.known.contains_key(&b));
        turns.done(a, &script(1));
        assert_eq!(turns.take().unwrap(), (a, script(2)));
        turns.done(a, &script(2));
        assert!(turns.take().is_none() && turns.known.is_empty() && turns.wanted.is_empty());
    }

    #[test]
    fn one_project_cannot_ask_for_everything() {
        let mut turns = Turns::default();
        turns.add(TeamId(1), (0..5000).map(script));
        assert_eq!(turns.wanted[&TeamId(1)].len(), MOST_WANTED);
        turns.add(TeamId(2), std::iter::empty());
        assert_eq!(turns.next.len(), 1);
    }
}
