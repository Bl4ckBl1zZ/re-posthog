//! `migrate report --counts`: a report that may be shown to others.
//!
//! It is written with the texts of this program only. `build.rs` gives us all of them, and
//! whatever is not one of them is not shown, wherever it stands: names, addresses, ids,
//! property names and the messages of databases become `…`. So a new text in a check cannot
//! show something by mistake. It can only be missing here.
//!
//! The tests are in `tests/`: their texts must not be among those of the program.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::sync::LazyLock;

use serde_json::Value;

use crate::progress::Severity;
use crate::report::Report;

const HIDDEN: &str = "…";
/// A text with less than this is no text of ours that says something.
const FEWEST_LETTERS: usize = 6;

/// Columns of tables whose numbers are ids of the source.
const IDS: [&str; 5] = ["id", "environment", "insight", "cohort", "flag"];

/// `there are {limit} or more` as `["there are ", " or more"]`.
struct Template {
    parts: Vec<String>,
    letters: usize,
}

struct Texts {
    whole: HashSet<String>,
    templates: Vec<Template>,
}

static TEXTS: LazyLock<Texts> = LazyLock::new(|| {
    let all: Vec<String> =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/texts.json")))
            .unwrap_or_default();
    let mut templates: Vec<Template> = all.iter().filter_map(|text| template(text)).collect();
    templates.sort_by_key(|template| std::cmp::Reverse(template.letters));
    Texts {
        whole: all.into_iter().collect(),
        templates,
    }
});

fn template(text: &str) -> Option<Template> {
    let mut parts = vec![String::new()];
    let mut rest = text.chars().peekable();
    while let Some(char) = rest.next() {
        match char {
            '{' if rest.peek() == Some(&'{') => {
                rest.next();
                parts.last_mut()?.push('{');
            }
            '{' => {
                rest.find(|&char| char == '}')?;
                parts.push(String::new());
            }
            '}' => {
                rest.next_if_eq(&'}')?;
                parts.last_mut()?.push('}');
            }
            char => parts.last_mut()?.push(char),
        }
    }
    let letters = parts.iter().flat_map(|part| part.chars());
    let letters = letters.filter(|char| char.is_alphabetic()).count();
    (parts.len() > 1 && letters >= FEWEST_LETTERS).then_some(Template { parts, letters })
}

impl Template {
    /// The text with only what is ours, and with what fits into its gaps.
    fn show(&self, text: &str, depth: usize) -> Option<String> {
        let [first, middle @ .., last] = self.parts.as_slice() else {
            return None;
        };
        let mut rest = text
            .strip_prefix(first.as_str())?
            .strip_suffix(last.as_str())?;
        let mut out = first.clone();
        for part in middle {
            // Two gaps side by side.
            let (gap, after) = if part.is_empty() {
                ("", rest)
            } else {
                rest.split_once(part.as_str())?
            };
            out.push_str(&show(gap, depth + 1));
            out.push_str(part);
            rest = after;
        }
        out.push_str(&show(rest, depth + 1));
        Some(out + last.as_str())
    }
}

/// The names that PostHog itself gives to its tables begin like this.
const TABLES: [&str; 6] = [
    "posthog_",
    "ee_",
    "sharded_",
    "kafka_",
    "writable_",
    "distributed_",
];

fn is_name(text: &str) -> bool {
    let is_part = |char: char| char.is_ascii_lowercase() || char.is_ascii_digit() || char == '_';
    text.len() <= 80 && text.chars().all(is_part)
}

fn is_size(text: &str) -> bool {
    text.split_once(' ').is_some_and(|(number, unit)| {
        ["bytes", "kB", "MB", "GB", "TB"].contains(&unit) && number.parse::<f64>().is_ok()
    })
}

fn show(text: &str, depth: usize) -> String {
    // A number or a single letter among our texts says nothing about where this one is from.
    let is_ours = |text: &str| {
        let letters = text.chars().filter(|char| char.is_alphabetic()).count();
        TEXTS.whole.contains(text) && (letters > 1 || !text.chars().any(char::is_alphanumeric))
    };
    if text.is_empty() || is_ours(text) {
        return text.into();
    }
    if depth < 4 {
        let mut templates = TEXTS.templates.iter();
        if let Some(found) = templates.find_map(|template| template.show(text, depth)) {
            return found;
        }
        for between in [", ", ". ", "."] {
            let parts: Vec<&str> = text.split(between).collect();
            if parts.len() > 1 {
                return list(parts.into_iter().map(|part| show(part, depth + 1)), between);
            }
        }
    }
    HIDDEN.into()
}

/// Leaves out what is the same as the one before it.
fn list(parts: impl Iterator<Item = String>, between: &str) -> String {
    let mut parts: Vec<String> = parts.collect();
    parts.dedup();
    parts.join(between)
}

fn item(entity: &str, text: &str) -> String {
    let is_table = entity == "tables" && TABLES.iter().any(|start| text.starts_with(start));
    if is_table && is_name(text) {
        return text.into();
    }
    show(text, 0)
}

fn day(text: &str) -> Option<&str> {
    let day = text.get(..10)?;
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    Some(day)
}

fn is_month(text: &str) -> bool {
    text.len() == 7 && day(&format!("{text}-01")).is_some()
}

fn value(name: &str, given: &Value) -> String {
    let version = |text: &str| {
        text.chars()
            .all(|char| char.is_ascii_digit() || char == '.')
    };
    match given {
        Value::Null => "-".into(),
        Value::Bool(_) | Value::Number(_) => given.to_string(),
        Value::String(text) if name == "ClickHouse version" && version(text) => text.clone(),
        Value::String(text) if is_size(text) || is_month(text) => text.clone(),
        Value::String(text) => day(text).map_or_else(|| show(text, 0), Into::into),
        // They say which version of PostHog it is.
        Value::Array(names) if name.starts_with("newest ") && name.ends_with(" migrations") => {
            let known = |name: &Value| match name.as_str() {
                Some(name) if is_name(name) && name.starts_with(|c: char| c.is_ascii_digit()) => {
                    name.to_owned()
                }
                _ => HIDDEN.into(),
            };
            names.iter().map(known).collect::<Vec<_>>().join(", ")
        }
        Value::Array(items) => format!("{} of them", items.len()),
        Value::Object(_) => HIDDEN.into(),
    }
}

/// Lines that look the same become one, with how many there were.
#[derive(Default)]
struct Lines(BTreeMap<String, (usize, i64)>);

impl Lines {
    fn add(&mut self, line: String, count: i64) {
        let line = self.0.entry(line).or_default();
        line.0 += 1;
        line.1 = line.1.saturating_add(count);
    }

    fn write(self, out: &mut String, title: &str) {
        if self.0.is_empty() {
            return;
        }
        let all: usize = self.0.values().map(|line| line.0).sum();
        let _ = writeln!(out, "\n{title} ({all})");
        for (line, (times, count)) in self.0 {
            let times = if times > 1 {
                format!(" [{times} times]")
            } else {
                String::new()
            };
            let _ = writeln!(out, "  {count:>10}  {line}{times}");
        }
    }
}

pub fn text(report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Counts of `migrate {}`: {}\nWithout names, ids, addresses and texts: {HIDDEN} stands for one.\n\
         {}, {} s, version {}",
        show(&report.step, 0),
        show(&report.result, 0).to_uppercase(),
        report.finished_at.format("%Y-%m-%d"),
        (report.finished_at - report.started_at).num_seconds(),
        env!("CARGO_PKG_VERSION"),
    );
    for (severity, title) in [
        (Severity::Blocker, "STOP"),
        (Severity::Warning, "Warnings"),
        (Severity::Info, "Notes"),
    ] {
        let mut lines = Lines::default();
        for found in &report.findings {
            let found = &found.finding;
            if found.severity == severity {
                let entity = show(&found.entity, 0);
                let item = item(&found.entity, &found.item);
                let item = if item.is_empty() {
                    item
                } else {
                    format!(" [{item}]")
                };
                lines.add(
                    format!("{entity}{item}: {}", show(&found.reason, 0)),
                    found.count,
                );
            }
        }
        lines.write(&mut out, title);
    }
    let mut lines = Lines::default();
    for skipped in &report.skipped {
        let line = format!("{}: {}", show(&skipped.entity, 0), show(&skipped.reason, 0));
        lines.add(line, skipped.count);
    }
    lines.write(&mut out, "A copy leaves these out");
    for section in &report.sections {
        let title = show(&section.title, 0);
        let _ = writeln!(
            out,
            "\n== {title} {} ({:.1} s)",
            section.result(),
            section.seconds
        );
        for open in &section.unanswered {
            // The message of a database can have anything in it.
            let _ = writeln!(out, "  NOT CHECKED  {}", show(&open.question, 0));
        }
        for (name, given) in &section.facts {
            let _ = writeln!(out, "  {}: {}", show(name, 0), value(name, given));
        }
        for table in &section.tables {
            let columns: Vec<String> = table.columns.iter().map(|name| show(name, 0)).collect();
            let _ = writeln!(out, "  {} ({})", show(&table.title, 0), columns.join(" | "));
            for row in &table.rows {
                let cells = row.iter().enumerate().map(|(n, cell)| {
                    let column = table.columns.get(n);
                    if cell.is_number() && column.is_some_and(|name| IDS.contains(&name.as_str())) {
                        return HIDDEN.into();
                    }
                    value("", cell)
                });
                let cells: Vec<String> = cells.collect();
                let _ = writeln!(out, "    {}", cells.join(" | "));
            }
            if table.more > 0 {
                let _ = writeln!(out, "    and {} more rows", table.more);
            }
        }
    }
    out
}
