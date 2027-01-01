//! Which exceptions are the same. PostHog's rules, so that issues that were copied from
//! there go on.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use uuid::Uuid;

use crate::stack::{Exception, Frame, Stack, hex, old_order, regex};

const MAX_MESSAGE: usize = 200;

#[derive(Debug, Clone)]
pub struct Fingerprint {
    pub value: String,
    /// `None` if a person or a rule decided.
    pub version: Option<&'static str>,
    decided_by: Value,
}

impl Fingerprint {
    /// What went into it, for the web app. `list` and `lib` are what it was made of. It is as
    /// long as the list, so it is only made for the one that counts.
    pub fn record(&self, list: &[Exception], lib: Option<&str>) -> Value {
        let Some(version) = self.version else {
            return self.decided_by.clone();
        };
        let old = version.ends_with("_legacy").then(|| old_order(list, lib));
        let old = old.flatten();
        let mut record = vec![];
        compute(old.as_deref().unwrap_or(list), lib, version, |one| {
            record.push(one());
        });
        record.into()
    }
}

/// Given by the client.
pub fn manual(value: &str) -> Fingerprint {
    let value = match value.len() > 64 {
        true => hex(&Sha512::digest(value)),
        false => value.replace('\0', "\u{fffd}"),
    };
    Fingerprint {
        value,
        version: None,
        decided_by: json!([{"type": "manual"}]),
    }
}

pub fn custom(rule: Uuid) -> Fingerprint {
    Fingerprint {
        value: format!("custom-rule:{rule}"),
        version: None,
        decided_by: json!([{"type": "custom", "rule_id": rule}]),
    }
}

/// From the best to the oldest. The first that has an issue counts, else the first.
pub fn automatic(list: &[Exception], lib: Option<&str>) -> Vec<Fingerprint> {
    let old = old_order(list, lib);
    let old = old.as_deref();
    let one = |list, version| compute(list, lib, version, |_| {});
    let mut all = vec![one(list, "v2")];
    all.extend(old.map(|old| one(old, "v2_legacy")));
    all.push(one(list, "v1"));
    all.extend(old.map(|old| one(old, "v1_legacy")));
    all
}

/// `record` can ask for each part of the record.
fn compute(
    list: &[Exception],
    lib: Option<&str>,
    version: &'static str,
    mut record: impl FnMut(&dyn Fn() -> Value),
) -> Fingerprint {
    let is_new = version.starts_with("v2");
    let mut hash = Sha512::new();
    let mut last = None;
    for exception in list {
        let kind = match version == "v2" && lib == Some("posthog-elixir") {
            true => without_process(&exception.kind),
            false => exception.kind.clone(),
        };
        hash.update(kind);
        let mut pieces = vec!["Exception Type"];
        let has_frames = matches!(exception.stack, Some(Stack::Resolved { .. }));
        if !has_frames {
            match is_new {
                true => hash.update(general_message(&exception.value)),
                false => hash.update(&exception.value),
            }
            pieces.push("Exception Message");
        }
        record(&|| json!({"type": "exception", "id": exception.id, "pieces": pieces}));
        let frames = exception.frames();
        let chosen = match is_new {
            true => frames.iter().collect(),
            false => own_frames(frames),
        };
        for frame in chosen {
            let pieces = add_frame(&mut hash, frame, is_new, &mut last);
            record(&|| json!({"type": "frame", "raw_id": frame.raw_id, "pieces": pieces}));
        }
    }
    Fingerprint {
        value: hex(&hash.finalize()),
        version: Some(version),
        decided_by: Value::Null,
    }
}

fn own_frames(frames: &[Frame]) -> Vec<&Frame> {
    if !frames.iter().any(|frame| frame.in_app) {
        return frames.first().into_iter().collect();
    }
    let any_resolved = frames.iter().any(|frame| frame.resolved);
    let own = frames.iter().filter(|frame| frame.in_app);
    own.filter(|frame| frame.resolved || !any_resolved)
        .collect()
}

/// `last` is the last source and what is general in it: many frames in a row have the same one, and
/// it can be long.
fn add_frame<'a>(
    hash: &mut Sha512,
    frame: &'a Frame,
    is_new: bool,
    last: &mut Option<(&'a str, String)>,
) -> Vec<&'static str> {
    let mut pieces = vec![];
    if let Some(source) = &frame.source {
        match is_new {
            true => {
                if last.as_ref().is_none_or(|(known, _)| known != source) {
                    *last = Some((source, general_source(source)));
                }
                hash.update(last.as_ref().map_or("", |(_, general)| general));
            }
            false => hash.update(source),
        }
        pieces.push("Source file name");
    }
    if let Some(module) = &frame.module {
        let module = match module.find('?') {
            Some(end) if is_new => &module[..end],
            _ => module,
        };
        hash.update(module);
        pieces.push("Module name");
    }
    if let Some(name) = &frame.resolved_name {
        hash.update(name);
        pieces.push("Resolved function name");
        return pieces;
    }
    hash.update(&frame.mangled_name);
    pieces.push("Mangled function name");
    if !is_new {
        for (number, piece) in [(frame.line, "Line number"), (frame.column, "Column number")] {
            if let Some(number) = number {
                hash.update(number.to_string());
                pieces.push(piece);
            }
        }
    }
    hash.update(&frame.lang);
    pieces.push("Language");
    pieces
}

/// Without what changes from build to build: `https://a/app-1b2c3d4e.js?v=1` is
/// `app-*.js`.
fn general_source(source: &str) -> String {
    static HASH: LazyLock<Regex> = LazyLock::new(|| regex(r"[A-Za-z0-9]{8,}"));
    let source = source.split('?').next().unwrap_or_default();
    let name = source.rsplit(['/', '\\']).next().unwrap_or_default();
    let replaced = HASH.replace_all(name, |found: &regex::Captures<'_>| {
        let word = &found[0];
        let is_hash = word.contains(|c: char| c.is_ascii_digit())
            || word.chars().all(|c| c.is_ascii_uppercase());
        if is_hash { "*" } else { word }.to_owned()
    });
    replaced.into_owned()
}

/// Without names, ids and numbers.
fn general_message(message: &str) -> String {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#"'[^']*'|"[^"]*""#));
    static ID: LazyLock<Regex> = LazyLock::new(|| {
        regex(
            "0x[0-9a-fA-F]+|[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-\
             [0-9a-fA-F]{12}|[0-9a-fA-F]{16,}",
        )
    });
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| regex(r"\d+(\.\d+)?"));
    let message = QUOTED.replace_all(message, "'*'");
    let message = ID.replace_all(&message, "*");
    let message = NUMBER.replace_all(&message, "#");
    message.chars().take(MAX_MESSAGE).collect()
}

fn without_process(kind: &str) -> String {
    static PROCESS: LazyLock<Regex> = LazyLock::new(|| regex(r"#PID<\d+\.\d+\.\d+>"));
    static WAIT: LazyLock<Regex> = LazyLock::new(|| regex(r"dropped from queue after \d+ms"));
    let kind = PROCESS.replace_all(kind, "#PID<*>");
    let kind = WAIT.replace_all(&kind, "dropped from queue after *ms");
    kind.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::parse;

    fn sha(text: &str) -> String {
        hex(&Sha512::digest(text))
    }

    fn list(kind: &str, value: &str, frames: Option<Value>) -> Vec<Exception> {
        let (mut list, _) = parse(&json!([{"type": kind, "value": value}])).unwrap();
        list[0].stack = frames.map(|frames| Stack::Resolved {
            frames: serde_json::from_value(frames).unwrap(),
        });
        list
    }

    #[test]
    fn messages_only_count_without_a_stack() {
        let one = list("E", "user 'ann' has 12 items in 0xff", None);
        let all = automatic(&one, None);
        assert_eq!(all[0].value, sha("Euser '*' has # items in *"));
        assert_eq!(all[1].value, sha("Euser 'ann' has 12 items in 0xff"));
        assert_eq!((all[0].version, all[1].version), (Some("v2"), Some("v1")));
        let empty = list("E", "text", Some(json!([])));
        assert_eq!(automatic(&empty, None)[0].value, sha("E"));
    }

    #[test]
    fn frames_count_as_in_posthog() {
        let frames = json!([
            {"source": "/a/chunk-PGUQKT6S.js?v=1", "resolved_name": "run", "resolved": true,
                "in_app": true, "lang": "javascript"},
            {"source": "lib.js", "mangled_name": "t", "line": 1, "column": 20, "in_app": true,
                "lang": "javascript"},
            {"source": "x.js", "mangled_name": "u", "in_app": false, "lang": "javascript"},
        ]);
        let all = automatic(&list("E", "m", Some(frames.clone())), None);
        let new = "Echunk-*.jsrunlib.jstjavascriptx.jsujavascript";
        assert_eq!(all[0].value, sha(new));
        // Only the resolved ones of the app.
        assert_eq!(all[1].value, sha("E/a/chunk-PGUQKT6S.js?v=1run"));
        let unresolved = json!([frames[1], frames[2]]);
        let all = automatic(&list("E", "m", Some(unresolved)), None);
        assert_eq!(all[1].value, sha("Elib.jst120javascript"));
        let foreign = json!([frames[2]]);
        let all = automatic(&list("E", "m", Some(foreign)), None);
        assert_eq!(all[1].value, sha("Ex.jsujavascript"));
    }

    #[test]
    fn frames_in_a_row_with_the_same_source() {
        let sources = ["a-1b2c3d4e.js", "a-1b2c3d4e.js", "b.js", "a-1b2c3d4e.js"];
        let frames =
            sources.map(|source| json!({"source": source, "mangled_name": "f", "lang": "x"}));
        let all = automatic(&list("E", "m", Some(json!(frames))), None);
        assert_eq!(all[0].value, sha("Ea-*.jsfxa-*.jsfxb.jsfxa-*.jsfx"));
    }

    #[test]
    fn long_manual_fingerprints_are_hashed() {
        assert_eq!(manual("mine").value, "mine");
        assert_eq!(manual(&"x".repeat(65)).value, sha(&"x".repeat(65)));
    }
}
