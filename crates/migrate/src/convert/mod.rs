//! Turns every stored format of insights, dashboard filters, cohorts, actions and
//! feature flags into the current one, or says why that is not possible.
//!
//! All functions are pure. They do not fail and do not panic: each returns a
//! [`Conversion`] with the new JSON, what became of the input, and one [`Note`] for
//! everything that was changed, lost or is not supported. Notes name the place in the
//! JSON and never contain property values, so they can be logged.
//!
//! Where a rule comes from is noted next to it, with these names (all MIT licensed
//! parts of PostHog, used as a source of behaviour):
//! - `filter_to_query`: PostHog's converter, removed in 6235c027cc (Python) and
//!   2547b6ddda (TypeScript, `filtersToQueryNode`)
//! - `mixins`: `posthog/models/filters/mixins` at 454531509c, the classes that read
//!   legacy filters when they were calculated
//! - `clean_properties`, `schema_migrations`, and other paths: PostHog at 91bf421c
//! - "no proof": our own reading; every one is also in the list in `README.md`

mod action;
mod cohort;
mod dashboard;
mod fields;
mod flag;
mod insight;
mod nodes;
mod properties;
mod upgrade;

use std::collections::{BTreeSet, HashSet};
use std::fmt;

use serde::Serialize;
use serde_json::Value;

pub use action::convert_action;
pub use cohort::{CohortRow, cohort_columns, convert_cohort};
pub use dashboard::{convert_dashboard_filters, convert_tile_overrides};
pub use flag::{FlagRow, OldForms, convert_flag};
pub use insight::convert_insight;

/// What the caller can do with [`Conversion::value`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// In the current format, and v1 can calculate it.
    Ready,
    /// Store it, but do not calculate it: something in it is not supported, and
    /// leaving that out would give wrong results. The notes say what. Store this
    /// outcome too: a part that could not be read is not in the value, so converting
    /// the value again may say `Ready`.
    KeptOnly,
    /// Could not be converted. The value is the stored JSON as it was.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    /// Written differently, with the same meaning.
    Changed,
    /// Something is gone or reads differently now.
    Lossy,
    /// Kept, but we cannot use it.
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Note {
    pub kind: NoteKind,
    /// Where in the stored JSON, such as `events[0].math`. A key that customers choose
    /// is `[key 0]`: the first key of that object in alphabetical order.
    pub path: String,
    pub message: String,
}

/// A setting that only changes how an insight is drawn, and that is not drawn here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct LostLook {
    /// In words, such as `place of the legend`.
    pub what: &'static str,
    /// In PostHog's schema, such as `TrendsFilter.legendPosition`.
    pub key: String,
}

#[derive(Clone, PartialEq, Serialize)]
pub struct Conversion {
    pub value: Value,
    pub outcome: Outcome,
    pub notes: Vec<Note>,
    /// Those of the notes that change the result: why it is not `Ready`.
    pub lost: Vec<Note>,
    /// Kept in `value`, without an effect here. The results are the same.
    pub looks: BTreeSet<LostLook>,
}

/// Without `value`, which can hold customer data.
impl fmt::Debug for Conversion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conversion")
            .field("outcome", &self.outcome)
            .field("notes", &self.notes)
            .finish_non_exhaustive()
    }
}

/// Collects notes and how bad things are.
#[derive(Debug, Default)]
struct Notes {
    list: Vec<Note>,
    seen: HashSet<Note>,
    lost: Vec<Note>,
    looks: BTreeSet<LostLook>,
    blocked: bool,
    failed: bool,
}

impl Notes {
    fn add(&mut self, kind: NoteKind, path: &str, message: impl Into<String>) {
        let note = Note {
            kind,
            path: path.to_owned(),
            message: message.into(),
        };
        if self.seen.insert(note.clone()) {
            self.list.push(note);
        }
    }

    fn changed(&mut self, path: &str, message: impl Into<String>) {
        self.add(NoteKind::Changed, path, message);
    }

    fn lossy(&mut self, path: &str, message: impl Into<String>) {
        self.add(NoteKind::Lossy, path, message);
    }

    /// Kept and not used, without an effect on results.
    fn unused(&mut self, path: &str, message: impl Into<String>) {
        self.add(NoteKind::Unsupported, path, message);
    }

    /// Kept, and the whole object must not be calculated because of it.
    fn block(&mut self, path: &str, message: impl Into<String>) {
        self.blocked = true;
        self.lose(path, message.into());
    }

    fn fail(&mut self, path: &str, message: impl Into<String>) {
        self.failed = true;
        self.lose(path, message.into());
    }

    fn lose(&mut self, path: &str, message: String) {
        let known = self.list.len();
        self.add(NoteKind::Unsupported, path, message);
        self.lost.extend(self.list.get(known).cloned());
    }

    fn finish(self, value: Value, original: impl FnOnce() -> Value) -> Conversion {
        let (value, outcome) = if self.failed {
            (original(), Outcome::Failed)
        } else if self.blocked {
            (value, Outcome::KeptOnly)
        } else {
            (value, Outcome::Ready)
        };
        Conversion {
            value,
            outcome,
            notes: self.list,
            lost: self.lost,
            looks: self.looks,
        }
    }
}

/// `serde_json` reads at most 128 levels, so stored JSON is never deeper.
const MAX_DEPTH: usize = 128;

/// Guards the recursive code against values that were not read from JSON text.
fn too_deep(root: &Value) -> bool {
    let mut stack = vec![(root, 1)];
    while let Some((value, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return true;
        }
        match value {
            Value::Array(items) => stack.extend(items.iter().map(|v| (v, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|v| (v, depth + 1))),
            _ => {}
        }
    }
    false
}

/// The answer to input that is nested too deeply. Null instead of the stored JSON,
/// because copying it would overflow the stack as well.
fn deep_failure() -> Conversion {
    let mut notes = Notes::default();
    notes.fail("", "nested too deeply to be read; the value here is null");
    notes.finish(Value::Null, || Value::Null)
}
