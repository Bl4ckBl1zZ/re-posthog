//! The result of a step, as text for people and as JSON for programs.

use std::fmt::Write as _;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::progress::{Finding, Fingerprint, Severity, StoredFinding};
use crate::secret::Redactor;

/// Exit codes of the program.
pub mod exit {
    /// Nothing to do.
    pub const CLEAN: u8 = 0;
    /// Something could not be checked or done. Run it again.
    pub const FAILED: u8 = 1;
    /// Wrong arguments or configuration. clap uses the same number.
    pub const USAGE: u8 = 2;
    /// Finished, with warnings.
    pub const WARNINGS: u8 = 3;
    /// Finished, and something stops the migration until it is solved or accepted.
    pub const BLOCKED: u8 = 4;
    /// Interrupted. The next run goes on from there.
    pub const INTERRUPTED: u8 = 5;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    /// Rows left out here because the table is too long.
    #[serde(default)]
    pub more: usize,
}

/// Rows that a copy will leave out, or that cannot be copied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub entity: String,
    pub reason: String,
    pub count: i64,
}

/// How many things a finding is about, and which ones if that is known. Give the ids
/// whenever there are any: only then does an acceptance end when others take their
/// place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub count: i64,
    pub ids: Option<Fingerprint>,
}

impl Found {
    pub fn of(ids: impl IntoIterator<Item = impl ToString>) -> Self {
        let mut count = 0;
        let ids = ids.into_iter().inspect(|_| count += 1);
        let ids = Fingerprint::of(ids);
        Self {
            count,
            ids: Some(ids),
        }
    }

    /// A number that is about `ids`, such as rows of these environments.
    pub fn about(count: i64, ids: impl IntoIterator<Item = impl ToString>) -> Self {
        Self {
            count,
            ids: Some(Fingerprint::of(ids)),
        }
    }
}

impl From<i64> for Found {
    fn from(count: i64) -> Self {
        Self { count, ids: None }
    }
}

/// One part of a report, such as one check.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub facts: Vec<(String, Value)>,
    pub tables: Vec<Table>,
    pub skipped: Vec<Skipped>,
    pub findings: Vec<Finding>,
    /// Questions without an answer. A section with any of them is not done.
    pub unanswered: Vec<Unanswered>,
    pub seconds: f64,
}

/// A question that got no answer. There is a blocker for each: accepting that one makes
/// this a warning, for as long as the problem is the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unanswered {
    pub question: String,
    pub problem: String,
    #[serde(default)]
    pub accepted: bool,
}

const NOT_CHECKED: &str = "could not be checked";
const LONGEST_TABLE: usize = 200;

impl Section {
    pub fn new(id: &str, title: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn fact(&mut self, name: impl Into<String>, value: impl Into<Value>) {
        self.facts.push((name.into(), value.into()));
    }

    /// Adds a table, unless it has no rows.
    pub fn table(&mut self, title: &str, columns: &[&str], mut rows: Vec<Vec<Value>>) {
        let more = rows.len().saturating_sub(LONGEST_TABLE);
        rows.truncate(LONGEST_TABLE);
        self.add_table(title, columns, rows, more);
    }

    /// A table that must not be cut, since any row of it can be the one that matters.
    pub fn whole_table(&mut self, title: &str, columns: &[&str], rows: Vec<Vec<Value>>) {
        self.add_table(title, columns, rows, 0);
    }

    fn add_table(&mut self, title: &str, columns: &[&str], rows: Vec<Vec<Value>>, more: usize) {
        if rows.is_empty() {
            return;
        }
        self.tables.push(Table {
            title: title.into(),
            columns: columns.iter().map(|&name| name.into()).collect(),
            rows,
            more,
        });
    }

    pub fn find(
        &mut self,
        severity: Severity,
        entity: &str,
        item: &str,
        reason: &str,
        found: Found,
    ) {
        let Found { count, ids } = found;
        if count == 0 {
            return;
        }
        let same =
            |old: &&mut Finding| old.entity == entity && old.item == item && old.reason == reason;
        if let Some(old) = self.findings.iter_mut().find(same) {
            old.count += count;
            old.ids = old.ids.zip(ids).map(|(a, b)| a.and(b));
            old.severity = old.severity.max(severity);
            return;
        }
        self.findings.push(Finding {
            severity,
            entity: entity.into(),
            item: item.into(),
            reason: reason.into(),
            count,
            ids,
        });
    }

    /// The operator should know it. Nothing is added when `count` is 0.
    pub fn info(&mut self, entity: &str, item: &str, reason: &str, found: impl Into<Found>) {
        self.find(Severity::Info, entity, item, reason, found.into());
    }

    /// Something will be different or missing at the target.
    pub fn warn(&mut self, entity: &str, item: &str, reason: &str, found: impl Into<Found>) {
        self.find(Severity::Warning, entity, item, reason, found.into());
    }

    /// Data would be lost or access would widen.
    pub fn block(&mut self, entity: &str, item: &str, reason: &str, found: impl Into<Found>) {
        self.find(Severity::Blocker, entity, item, reason, found.into());
    }

    /// Rows that the copy will leave out.
    pub fn skip(&mut self, entity: &str, reason: &str, count: i64) {
        if count > 0 {
            self.skipped.push(Skipped {
                entity: entity.into(),
                reason: reason.into(),
                count,
            });
        }
    }

    /// A list that was read with `LIMIT`: if it is full, the rest was not looked at.
    pub fn whole_list<T>(&mut self, what: &str, rows: &[T], limit: usize) {
        if rows.len() >= limit {
            let problem = format!("there are {limit} or more; the rest was not looked at");
            self.unanswered(what, &problem);
        }
    }

    /// A question that got no answer. It is never taken for a good answer.
    pub fn unanswered(&mut self, question: &str, error: &impl std::fmt::Display) {
        let problem = error.to_string();
        let same = Found::of([&problem]);
        self.block(&self.id.clone(), question, NOT_CHECKED, same);
        self.unanswered.push(Unanswered {
            question: question.into(),
            problem,
            accepted: false,
        });
    }

    pub fn result(&self) -> &'static str {
        if self.unanswered.iter().any(|open| !open.accepted) {
            return "INCOMPLETE";
        }
        if !self.unanswered.is_empty() {
            return "NOT CHECKED, ACCEPTED";
        }
        match self.findings.iter().map(|finding| finding.severity).max() {
            Some(Severity::Blocker) => "STOP",
            Some(Severity::Warning) => "WARN",
            _ => "PASS",
        }
    }

    pub fn clean(&mut self, redactor: &Redactor) {
        for (name, value) in &mut self.facts {
            *name = redactor.clean(name);
            redactor.clean_json(value);
        }
        for table in &mut self.tables {
            for value in table.rows.iter_mut().flatten() {
                redactor.clean_json(value);
            }
        }
        for skipped in &mut self.skipped {
            skipped.entity = redactor.clean(&skipped.entity);
            skipped.reason = redactor.clean(&skipped.reason);
        }
        for finding in &mut self.findings {
            finding.entity = redactor.clean(&finding.entity);
            finding.item = redactor.clean(&finding.item);
            finding.reason = redactor.clean(&finding.reason);
        }
        for open in &mut self.unanswered {
            open.question = redactor.clean(&open.question);
            open.problem = redactor.clean(&open.problem);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    /// Version of this format.
    pub format: u32,
    pub tool: String,
    pub step: String,
    pub source: String,
    pub started_at: DateTime<Utc>,
    pub finished_at: DateTime<Utc>,
    pub paused_seconds: u64,
    pub result: String,
    pub exit_code: u8,
    /// What a copy would leave out, over all sections.
    pub skipped: Vec<Skipped>,
    /// Findings with their ids for `migrate accept`.
    pub findings: Vec<StoredFinding>,
    pub sections: Vec<Section>,
}

impl Report {
    pub fn new(
        step: &str,
        source: &str,
        started_at: DateTime<Utc>,
        mut sections: Vec<Section>,
        mut findings: Vec<StoredFinding>,
    ) -> Self {
        findings.sort_by_key(|finding| (std::cmp::Reverse(finding.finding.severity), finding.id));
        for section in &mut sections {
            for open in &mut section.unanswered {
                open.accepted = findings.iter().any(|found| {
                    let Finding {
                        entity,
                        item,
                        reason,
                        ..
                    } = &found.finding;
                    let names = (entity, item, reason.as_str());
                    found.accepted_at.is_some()
                        && names == (&section.id, &open.question, NOT_CHECKED)
                });
            }
        }
        let questions = || sections.iter().flat_map(|section| &section.unanswered);
        let skipped = sections.iter().flat_map(|section| section.skipped.clone());
        let open = findings
            .iter()
            .filter(|finding| finding.accepted_at.is_none())
            .map(|finding| finding.finding.severity)
            .max();
        // An accepted question is still one that nobody has answered.
        let open = open.max(questions().next().map(|_| Severity::Warning));
        let (result, exit_code) = if questions().any(|open| !open.accepted) {
            ("incomplete", exit::FAILED)
        } else {
            match open {
                Some(Severity::Blocker) => ("blocked", exit::BLOCKED),
                Some(Severity::Warning) => ("warnings", exit::WARNINGS),
                _ => ("clean", exit::CLEAN),
            }
        };
        Self {
            format: 1,
            tool: env!("CARGO_PKG_VERSION").into(),
            step: step.into(),
            source: source.into(),
            started_at,
            finished_at: Utc::now(),
            paused_seconds: 0,
            result: result.into(),
            exit_code,
            skipped: skipped.collect(),
            findings,
            sections,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let time = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Secs, true);
        let seconds = (self.finished_at - self.started_at).num_seconds();
        let _ = writeln!(
            out,
            "migrate {} for source \"{}\": {}\n{} to {} ({seconds} s, paused {} s)",
            self.step,
            self.source,
            self.result.to_uppercase(),
            time(self.started_at),
            time(self.finished_at),
            self.paused_seconds,
        );
        for (severity, title) in [
            (Severity::Blocker, "STOP: solve or accept these"),
            (Severity::Warning, "Warnings"),
        ] {
            let found = self
                .findings
                .iter()
                .filter(|finding| finding.finding.severity == severity);
            let lines: Vec<String> = found.map(finding_line).collect();
            if !lines.is_empty() {
                let _ = writeln!(out, "\n{title} ({})\n{}", lines.len(), lines.join("\n"));
            }
        }
        if !self.skipped.is_empty() {
            out.push_str("\nA copy leaves these out\n");
            for skipped in &self.skipped {
                let _ = writeln!(
                    out,
                    "  {:>10}  {}: {}",
                    group(skipped.count),
                    skipped.entity,
                    skipped.reason
                );
            }
        }
        for section in &self.sections {
            let _ = writeln!(
                out,
                "\n== {} [{}] {} ({:.1} s)",
                section.title,
                section.id,
                section.result(),
                section.seconds
            );
            for Unanswered {
                question,
                problem,
                accepted,
            } in &section.unanswered
            {
                let accepted = if *accepted { ", accepted" } else { "" };
                let _ = writeln!(out, "  NOT CHECKED{accepted}  {question}: {problem}");
            }
            for (name, value) in &section.facts {
                let _ = writeln!(out, "  {name}: {}", show(value));
            }
            for finding in &section.findings {
                if finding.severity == Severity::Info {
                    let _ = writeln!(out, "  note: {}", describe(finding));
                }
            }
            for table in &section.tables {
                write_table(&mut out, table);
            }
        }
        out
    }
}

fn describe(finding: &Finding) -> String {
    let item = if finding.item.is_empty() {
        String::new()
    } else {
        format!(" [{}]", finding.item)
    };
    let count = if finding.count == 1 {
        String::new()
    } else {
        format!(" ({})", group(finding.count))
    };
    format!("{}{item}: {}{count}", finding.entity, finding.reason)
}

fn finding_line(finding: &StoredFinding) -> String {
    let accepted = if finding.accepted_at.is_some() {
        " (accepted)"
    } else {
        ""
    };
    format!(
        "  #{:<4} {}{accepted}",
        finding.id,
        describe(&finding.finding)
    )
}

fn show(value: &Value) -> String {
    match value {
        Value::Null => "-".into(),
        Value::String(text) => text.clone(),
        Value::Number(number) => number.as_i64().map_or_else(|| number.to_string(), group),
        Value::Bool(true) => "yes".into(),
        Value::Bool(false) => "no".into(),
        Value::Array(items) => items.iter().map(show).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// `1234567` as `1 234 567`. Numbers up to 9999 stay as they are.
fn group(number: i64) -> String {
    let digits = number.unsigned_abs().to_string();
    if digits.len() <= 4 {
        return number.to_string();
    }
    let mut out = String::new();
    for (n, digit) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(digit);
    }
    if number < 0 { format!("-{out}") } else { out }
}

/// `12.3 GB`.
pub fn bytes(size: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let mut size = size as f64;
    for unit in ["bytes", "kB", "MB", "GB"] {
        if size < 1000.0 {
            let digits = usize::from(unit != "bytes" && size < 100.0);
            return format!("{size:.digits$} {unit}");
        }
        size /= 1000.0;
    }
    format!("{size:.1} TB")
}

fn write_table(out: &mut String, table: &Table) {
    let mut lines: Vec<Vec<String>> = vec![table.columns.clone()];
    lines.extend(table.rows.iter().map(|row| row.iter().map(show).collect()));
    let width = |column: usize| {
        let cells = lines.iter().filter_map(|line| line.get(column));
        cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
    };
    let widths: Vec<usize> = (0..table.columns.len()).map(width).collect();
    let _ = writeln!(out, "\n  {}", table.title);
    for (n, line) in lines.iter().enumerate() {
        let mut text = String::new();
        for (column, cell) in line.iter().enumerate() {
            let pad = " ".repeat(widths[column].saturating_sub(cell.chars().count()));
            let number = n > 0 && table.rows[n - 1][column].is_number();
            let (before, after) = if number { (&*pad, "") } else { ("", &*pad) };
            let _ = write!(text, "  {before}{cell}{after}");
        }
        let _ = writeln!(out, "  {}", text.trim_end());
    }
    if table.more > 0 {
        let _ = writeln!(out, "    and {} more rows", table.more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unanswered_question_is_never_a_pass() {
        let mut section = Section::new("a", "A");
        assert_eq!(section.result(), "PASS");
        section.warn("x", "", "same", 2);
        section.warn("x", "", "same", 3);
        section.warn("x", "", "nothing", 0);
        assert_eq!(section.findings.len(), 1);
        assert_eq!(section.findings[0].count, 5);
        assert_eq!(section.result(), "WARN");
        section.unanswered("rows", &"too slow");
        assert_eq!(section.result(), "INCOMPLETE");
        let report = Report::new("check", "s", Utc::now(), vec![section], Vec::new());
        assert_eq!(report.exit_code, exit::FAILED);
    }

    #[test]
    fn a_full_list_is_a_question() {
        let mut section = Section::new("x", "X");
        section.whole_list("things", &[1, 2], 3);
        assert!(section.unanswered.is_empty());
        section.whole_list("things", &[1, 2, 3], 3);
        assert_eq!(section.unanswered[0].question, "things");
        assert_eq!(section.result(), "INCOMPLETE");
    }

    #[test]
    fn accepted_blockers_do_not_stop() {
        let mut stored = StoredFinding {
            id: 1,
            step: "check".into(),
            finding: Finding {
                severity: Severity::Blocker,
                entity: "x".into(),
                item: String::new(),
                reason: "y".into(),
                count: 1,
                ids: None,
            },
            accepted_at: None,
        };
        let code = |finding: &StoredFinding| {
            Report::new("check", "s", Utc::now(), vec![], vec![finding.clone()]).exit_code
        };
        assert_eq!(code(&stored), exit::BLOCKED);
        stored.accepted_at = Some(Utc::now());
        assert_eq!(code(&stored), exit::CLEAN);
    }

    #[test]
    fn numbers_are_readable() {
        assert_eq!(group(9999), "9999");
        assert_eq!(group(1_234_567), "1 234 567");
        assert_eq!(group(-12_345), "-12 345");
        assert_eq!(bytes(1), "1 bytes");
        assert_eq!(bytes(26_000_000_000), "26.0 GB");
    }
}
