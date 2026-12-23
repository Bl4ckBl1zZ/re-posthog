//! What the converters make of stored insights, dashboards, cohorts, actions and flags,
//! so that an operator sees before the copy what will not show.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::accounts::ids;
use crate::convert::{Conversion, LostLook, NoteKind, Outcome};
use crate::progress::Severity;
use crate::report::{Found, Section};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    Ready,
    WithLoss,
    KeptOnly,
    Failed,
}

/// By kind of thing, such as `insights`.
#[derive(Default)]
pub struct Formats {
    things: BTreeMap<(&'static str, Fate), BTreeSet<i64>>,
    /// Kind of note and its text. Notes hold no values of customers.
    notes: BTreeMap<(&'static str, &'static str, String), BTreeSet<i64>>,
    looks: BTreeMap<(&'static str, LostLook), BTreeSet<i64>>,
}

impl Formats {
    pub fn add(&mut self, thing: &'static str, id: i64, conversion: &Conversion) {
        // Written differently, with the same meaning: nobody has to know.
        let notes = conversion.notes.iter();
        let notes = notes.filter(|note| note.kind != NoteKind::Changed);
        let mut fate = match conversion.outcome {
            Outcome::Ready => Fate::Ready,
            Outcome::KeptOnly => Fate::KeptOnly,
            Outcome::Failed => Fate::Failed,
        };
        for note in notes {
            fate = fate.max(Fate::WithLoss);
            let kind = if note.kind == NoteKind::Lossy {
                "changed or lost"
            } else {
                "not supported"
            };
            let key = (thing, kind, note.message.clone());
            self.notes.entry(key).or_default().insert(id);
        }
        for look in &conversion.looks {
            fate = fate.max(Fate::WithLoss);
            let key = (thing, look.clone());
            self.looks.entry(key).or_default().insert(id);
        }
        self.things.entry((thing, fate)).or_default().insert(id);
    }

    pub fn report(&self, section: &mut Section) {
        let names: BTreeSet<&str> = self.things.keys().map(|(thing, _)| *thing).collect();
        let none = BTreeSet::new();
        let mut rows = Vec::new();
        for thing in names {
            let list = |fate| self.things.get(&(thing, fate)).unwrap_or(&none);
            let all = [Fate::Ready, Fate::WithLoss, Fate::KeptOnly, Fate::Failed].map(list);
            let mut row = vec![json!(thing)];
            row.extend(all.iter().map(|list| json!(list.len())));
            rows.push(row);
            // A flag that is not evaluated gives another value to the users of an app, and so
            // does one with a cohort that is lost.
            let (lost, failed) = match thing {
                "flags" => (Severity::Blocker, Severity::Blocker),
                "cohorts" => (Severity::Warning, Severity::Blocker),
                _ => (Severity::Warning, Severity::Warning),
            };
            let kept = match thing {
                "insights" => {
                    "lose a part of them. Their numbers can be wrong, and each place that shows \
                     them says so, or they will not show at all. See the table of lost parts below"
                }
                _ => {
                    "are kept, but the new instance cannot calculate them, so they will not show. \
                     See the notes below"
                }
            };
            for (list, severity, reason) in [
                (
                    all[1],
                    Severity::Warning,
                    "are converted, and something of them is lost or not used. See the notes and the \
                     lost looks below",
                ),
                (all[2], lost, kept),
                (
                    all[3],
                    failed,
                    "cannot be converted and are kept as they are, so they will not show. See the \
                     notes below",
                ),
            ] {
                section.find(severity, thing, &ids(list), reason, Found::of(list));
            }
        }
        let columns = [
            "what",
            "ready",
            "ready with loss",
            "kept, a part is lost",
            "failed",
        ];
        section.whole_table("What the conversion makes of them", &columns, rows);
        let mut notes: Vec<_> = self.notes.iter().collect();
        notes.sort_by_key(|(_, list)| std::cmp::Reverse(list.len()));
        let rows = notes.into_iter().map(|((thing, kind, text), list)| {
            vec![
                json!(thing),
                json!(kind),
                json!(text),
                json!(list.len()),
                json!(ids(list)),
            ]
        });
        let columns = ["what", "kind", "note", "number", "ids"];
        section.whole_table("Notes of the conversion", &columns, rows.collect());
        self.report_looks(section);
    }
}

impl Formats {
    /// One finding for each kind of look, and all keys in a table.
    fn report_looks(&self, section: &mut Section) {
        let mut kinds: BTreeMap<(&str, &str), BTreeSet<i64>> = BTreeMap::new();
        for ((thing, look), list) in &self.looks {
            kinds.entry((thing, look.what)).or_default().extend(list);
        }
        for ((thing, what), list) in &kinds {
            let reason = "have a look or setting that the new instance does not have. Their \
                          results are the same, and the page of the insight names it";
            section.find(Severity::Warning, thing, what, reason, Found::of(list));
        }
        let mut looks: Vec<_> = self.looks.iter().collect();
        looks.sort_by_key(|(_, list)| std::cmp::Reverse(list.len()));
        let rows = looks.into_iter().map(|((thing, look), list)| {
            vec![
                json!(thing),
                json!(look.what),
                json!(look.key),
                json!(list.len()),
                json!(ids(list)),
            ]
        });
        let columns = ["what", "look or setting", "in PostHog", "number", "ids"];
        section.whole_table("Lost looks and settings", &columns, rows.collect());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::convert::Note;

    #[test]
    fn sums_up_by_fate_and_note() {
        let conversion = |outcome, kinds: &[NoteKind]| Conversion {
            value: Value::Null,
            outcome,
            notes: kinds
                .iter()
                .map(|kind| Note {
                    kind: *kind,
                    path: "a".into(),
                    message: "because".into(),
                })
                .collect(),
            lost: vec![],
            looks: BTreeSet::new(),
        };
        let mut formats = Formats::default();
        formats.add(
            "flags",
            1,
            &conversion(Outcome::Ready, &[NoteKind::Changed]),
        );
        formats.add("flags", 2, &conversion(Outcome::Ready, &[NoteKind::Lossy]));
        formats.add(
            "flags",
            3,
            &conversion(Outcome::KeptOnly, &[NoteKind::Unsupported]),
        );
        formats.add("flags", 4, &conversion(Outcome::Failed, &[NoteKind::Lossy]));
        let looks = ["A.legend", "B.legend"].map(|key| LostLook {
            what: "the legend",
            key: key.into(),
        });
        let mut drawn = conversion(Outcome::Ready, &[]);
        drawn.looks.extend(looks);
        formats.add("insights", 5, &drawn);
        let mut section = Section::new("flags", "Flags");
        formats.report(&mut section);
        assert_eq!(
            section.tables[0].rows,
            [
                json!(["flags", 1, 1, 1, 1]),
                json!(["insights", 0, 1, 0, 0])
            ]
            .map(|row| row.as_array().unwrap().clone())
        );
        let found: Vec<_> = section
            .findings
            .iter()
            .map(|found| (found.severity, found.item.as_str()))
            .collect();
        let blocker = Severity::Blocker;
        assert_eq!(
            found,
            [
                (Severity::Warning, "2"),
                (blocker, "3"),
                (blocker, "4"),
                (Severity::Warning, "5"),
                (Severity::Warning, "the legend")
            ]
        );
        // One insight with two keys of the same kind is one insight.
        assert_eq!(section.findings[4].count, 1);
        assert_eq!(section.tables[2].rows.len(), 2);
        let notes = &section.tables[1].rows;
        assert_eq!(notes[0][2..], [json!("because"), json!(2), json!("2, 4")]);
    }
}
