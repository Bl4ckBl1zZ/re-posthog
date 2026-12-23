//! Groups logs that say the same with other numbers, ids and times in them.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;
use serde_json::value::RawValue;

use crate::rows::fields;

/// Longer texts are cut before they are compared.
pub const MAX_TEXT: usize = 1000;
const EXAMPLES: usize = 3;
const MONTH: &str = "(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)";

/// Name of the placeholder, what it stands for, and that for ClickHouse. The first that
/// fits at a place counts.
static KINDS: LazyLock<Vec<(&str, String)>> = LazyLock::new(|| {
    let time = r"\d{2}:\d{2}:\d{2}(?:[.,]\d+)?";
    vec![
        (
            "timestamp",
            format!(r"\d{{4}}-\d{{2}}-\d{{2}}[T ]{time}(?:Z|[+-]\d{{2}}:?\d{{2}})?"),
        ),
        (
            "timestamp",
            format!(r"\d{{1,2}}/{MONTH}/\d{{4}}:{time}(?: [+-]\d{{4}})?"),
        ),
        ("timestamp", format!(r"{MONTH} +\d{{1,2}} {time}")),
        (
            "uuid",
            "[0-9a-fA-F]{8}-(?:[0-9a-fA-F]{4}-){3}[0-9a-fA-F]{12}".into(),
        ),
        (
            "email",
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}".into(),
        ),
        ("ip", r"\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}".into()),
        ("hex", "0x[0-9a-fA-F]+".into()),
        ("hex", "[0-9a-fA-F]{16,}".into()),
        ("num", r"\d+(?:\.\d+)?".into()),
    ]
});

static MASK: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let kinds = KINDS.iter().map(|(_, pattern)| format!("({pattern})"));
    let all = kinds.collect::<Vec<_>>().join("|");
    // Not within a word, but `12ms` has a number.
    Regex::new(&format!(r"\b(?:{all})")).ok()
});

/// What a log says: in JSON the message, if there is one.
fn message(body: &str) -> String {
    let found = Some(body)
        .filter(|body| body.starts_with('{'))
        .and_then(|body| fields(body, ["message", "msg", "event"]));
    let text = found
        .into_iter()
        .flatten()
        .find_map(|raw: Option<&RawValue>| {
            let text = serde_json::from_str::<String>(raw?.get()).ok()?;
            (!text.is_empty()).then_some(text)
        });
    let words = text.as_deref().unwrap_or(body).split_whitespace();
    words.collect::<Vec<_>>().join(" ")
}

/// `Connected to <ip> in <num>ms`
fn mask(text: &str) -> String {
    let Some(mask) = MASK.as_ref() else {
        return text.to_owned();
    };
    let replaced = mask.replace_all(text, |found: &Captures<'_>| {
        let mut kinds = KINDS.iter().enumerate();
        let kind = kinds.find(|(index, _)| found.get(index + 1).is_some());
        format!("<{}>", kind.map_or("num", |(_, (name, _))| name))
    });
    replaced.into_owned()
}

/// Finds the logs of a pattern again. `None` if it would find nearly everything.
fn regex_of(pattern: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = pattern;
    let mut literal = 0;
    while !rest.is_empty() {
        let known = KINDS.iter().map(|(name, _)| *name);
        let placeholder = known.into_iter().find(|name| {
            let after = rest
                .strip_prefix('<')
                .and_then(|rest| rest.strip_prefix(name));
            after.is_some_and(|after| after.starts_with('>'))
        });
        if let Some(name) = placeholder {
            let same = KINDS.iter().filter(|(other, _)| *other == name);
            let same: Vec<&str> = same.map(|(_, pattern)| pattern.as_str()).collect();
            out.push_str(&format!("(?:{})", same.join("|")));
            rest = &rest[name.len() + 2..];
            continue;
        }
        let next = rest.chars().next()?;
        if next == ' ' {
            out.push_str(r"\s+");
        } else {
            out.push_str(&regex::escape(next.encode_utf8(&mut [0; 4])));
            literal += 1;
        }
        rest = &rest[next.len_utf8()..];
    }
    (literal >= 3).then_some(out)
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct Line {
    pub body: String,
    pub severity_text: String,
    pub service_name: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Default, serde::Serialize, utoipa::ToSchema)]
pub struct Pattern {
    /// The text with `<num>`, `<ip>`, `<uuid>`, `<hex>`, `<email>` and `<timestamp>`.
    pub pattern: String,
    /// In what was looked at.
    pub count: u64,
    /// In the whole time.
    pub estimated_count: u64,
    pub volume_share_pct: f64,
    /// With severity error or fatal.
    pub error_count: u64,
    pub estimated_error_count: u64,
    pub first_seen: String,
    pub last_seen: String,
    /// The most frequent first.
    pub services: Vec<String>,
    #[schema(value_type = Vec<Object>)]
    pub examples: Vec<Value>,
    /// Finds these logs as a filter on the message. Null if there is none.
    pub match_regex: Option<String>,
}

#[derive(Default)]
struct Group {
    pattern: Pattern,
    services: HashMap<String, u64>,
}

/// The most frequent first. `total` is how many logs there are in the whole time.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn find(lines: Vec<Line>, total: u64, limit: usize) -> Vec<Pattern> {
    let scanned = lines.len().max(1) as f64;
    let scale = |count: u64| (count as f64 / scanned * total as f64).round() as u64;
    let mut groups: HashMap<String, Group> = HashMap::new();
    for line in lines {
        let group = groups.entry(mask(&message(&line.body))).or_default();
        let pattern = &mut group.pattern;
        pattern.count += 1;
        if matches!(line.severity_text.as_str(), "error" | "fatal") {
            pattern.error_count += 1;
        }
        if pattern.first_seen.is_empty() || line.timestamp < pattern.first_seen {
            pattern.first_seen.clone_from(&line.timestamp);
        }
        if line.timestamp > pattern.last_seen {
            pattern.last_seen.clone_from(&line.timestamp);
        }
        if pattern.examples.len() < EXAMPLES {
            pattern.examples.push(serde_json::json!({
                "body": line.body, "severity_text": line.severity_text,
                "service_name": line.service_name, "timestamp": line.timestamp,
            }));
        }
        *group.services.entry(line.service_name).or_default() += 1;
    }
    let mut found: Vec<Pattern> = groups
        .into_iter()
        .map(|(text, group)| {
            let mut services: Vec<_> = group.services.into_iter().collect();
            services.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let is_whole = |example: &Value| {
                let body = example["body"].as_str().unwrap_or_default();
                !body.starts_with('{') && body.chars().count() < MAX_TEXT
            };
            let regex = group.pattern.examples.iter().all(is_whole);
            Pattern {
                match_regex: regex.then(|| regex_of(&text)).flatten(),
                estimated_count: scale(group.pattern.count),
                estimated_error_count: scale(group.pattern.error_count),
                volume_share_pct: group.pattern.count as f64 / scanned * 100.0,
                services: services
                    .into_iter()
                    .map(|(name, _)| name)
                    .take(10)
                    .collect(),
                pattern: text,
                ..group.pattern
            }
        })
        .collect();
    found.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.pattern.cmp(&b.pattern))
    });
    found.truncate(limit);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_parts_are_masked() {
        for (text, expected) in [
            (
                "Connected to 10.0.0.1 in 12ms",
                "Connected to <ip> in <num>ms",
            ),
            ("2026-01-02T03:04:05.678Z  user 5", "<timestamp> user <num>"),
            (
                "id 0af76519-16cd-43dd-8448-eb211c80319c 0xff deadbeefdeadbeef",
                "id <uuid> <hex> <hex>",
            ),
            ("mail to a.b@example.com", "mail to <email>"),
            ("utf8 v2 stays", "utf8 v2 stays"),
            (r#"{"level":"info","msg":"took 7 s"}"#, "took <num> s"),
        ] {
            assert_eq!(mask(&message(text)), expected);
        }
    }

    #[test]
    fn a_pattern_finds_its_logs() {
        let regex = regex_of("Connected to <ip> in <num>ms (<b>)").unwrap();
        let regex = Regex::new(&regex).unwrap();
        assert!(regex.is_match("Connected  to 10.0.0.1 in 12ms (<b>)"));
        assert!(!regex.is_match("Connected to host in 12ms (<b>)"));
        assert_eq!(regex_of("<num> <num>"), None);
    }

    #[test]
    fn groups_are_counted() {
        let line = |body: &str, severity: &str, time: &str| Line {
            body: body.into(),
            severity_text: severity.into(),
            service_name: "a".into(),
            timestamp: time.into(),
        };
        let lines = vec![
            line("n 1", "error", "2"),
            line("n 2", "info", "1"),
            line("other", "info", "3"),
        ];
        let found = find(lines, 30, 10);
        assert_eq!((found[0].count, found[0].estimated_count), (2, 20));
        assert_eq!((&*found[0].first_seen, &*found[0].last_seen), ("1", "2"));
        assert_eq!(found[0].estimated_error_count, 10);
        assert_eq!(found.len(), 2);
    }
}
