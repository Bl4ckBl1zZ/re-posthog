//! Reads the items of one upload: what is stored of them, and what is counted.

use crate::json::{cut, fields, items, number, string};

const SKEW_STEP_MS: f64 = 5.0 * 60.0 * 1000.0;
/// The largest time that a JavaScript `Date` can hold.
const MAX_TIME: f64 = 8.64e15;
const MAX_URL_UNITS: usize = 4096;
const MAX_LOG_UNITS: usize = 2999;
/// Different ones in an upload. Each is a row of its own.
const MAX_LOGS: usize = 10_000;
/// Twice the largest record. The window is repeated for each event, so a small upload
/// could become a huge one.
const MAX_LINES: usize = 128 << 20;

const INCREMENTAL: f64 = 3.0;
const CUSTOM: f64 = 5.0;
const PLUGIN: f64 = 6.0;

/// Added up over the blocks of a recording. Counted as in PostHog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    pub event_count: u32,
    pub click_count: u32,
    pub keypress_count: u32,
    pub mouse_activity_count: u32,
    pub console_log_count: u32,
    pub console_warn_count: u32,
    pub console_error_count: u32,
    pub active_milliseconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConsoleLog {
    /// Milliseconds.
    pub timestamp: i64,
    /// `info`, `warn` or `error`.
    pub level: &'static str,
    pub message: String,
}

/// When something happened, and if it shows that the user was active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub timestamp: i64,
    pub active: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Upload {
    /// `["<window>",<event>]` and a line feed for each event.
    pub lines: Vec<u8>,
    /// Without the active time, which depends on the uploads around it.
    pub figures: Figures,
    pub first_timestamp: i64,
    pub last_timestamp: i64,
    pub first_url: String,
    pub activity: Vec<Activity>,
    pub console_logs: Vec<ConsoleLog>,
    /// Items without a usable time. The player cannot place them.
    pub skipped: usize,
}

/// How far the client's clock is ahead. Rounded, so that all uploads of a recording
/// are corrected by the same amount and keep their order.
pub fn clock_skew(sent_at: Option<i64>, received_at: i64) -> i64 {
    let Some(sent_at) = sent_at else {
        return 0;
    };
    let steps = (sent_at.saturating_sub(received_at)) as f64 / SKEW_STEP_MS;
    // As `Math.round`: a half goes up.
    ((steps + 0.5).floor() * SKEW_STEP_MS) as i64
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    /// No item has a time.
    Empty,
    TooLarge,
}

pub fn read(json: &str, window_id: &str, skew: i64, with_logs: bool) -> Result<Upload, Unusable> {
    let window = serde_json::Value::from(window_id).to_string();
    let mut upload = Upload {
        first_timestamp: i64::MAX,
        last_timestamp: i64::MIN,
        ..Upload::default()
    };
    upload.lines.reserve(json.len() + json.len() / 16);
    for event in items(json) {
        let [kind, time, data] = fields(event, ["type", "timestamp", "data"]);
        let valid = |time: &f64| *time > 0.0 && *time <= MAX_TIME;
        let Some((text, time)) = time.and_then(|text| Some((text, number(text).filter(valid)?)))
        else {
            upload.skipped += 1;
            continue;
        };
        let timestamp = time.floor() as i64 - skew;
        upload.first_timestamp = upload.first_timestamp.min(timestamp);
        upload.last_timestamp = upload.last_timestamp.max(timestamp);

        // Room for the brackets and a corrected time.
        if upload.lines.len() + window.len() + event.len() + 64 > MAX_LINES {
            return Err(Unusable::TooLarge);
        }
        let lines = &mut upload.lines;
        lines.push(b'[');
        lines.extend(window.as_bytes());
        lines.push(b',');
        if skew == 0 {
            push_line(lines, event);
        } else {
            // Only the number changes, everything around it stays.
            let start = text.as_ptr() as usize - event.as_ptr() as usize;
            push_line(lines, &event[..start]);
            let corrected = match text.parse::<i64>() {
                Ok(time) => (time - skew).to_string(),
                Err(_) => (time - skew as f64).to_string(),
            };
            lines.extend(corrected.as_bytes());
            push_line(lines, &event[start + text.len()..]);
        }
        lines.extend(b"]\n");
        upload.count(kind.and_then(number), data, timestamp, with_logs);
    }
    if upload.figures.event_count == 0 {
        return Err(Unusable::Empty);
    }
    Ok(upload)
}

/// JSON text only has line feeds between values, never in strings.
fn push_line(lines: &mut Vec<u8>, json: &str) {
    let start = lines.len();
    lines.extend(json.as_bytes());
    for byte in &mut lines[start..] {
        if matches!(byte, b'\n' | b'\r') {
            *byte = b' ';
        }
    }
}

impl Upload {
    fn count(&mut self, kind: Option<f64>, data: Option<&str>, timestamp: i64, with_logs: bool) {
        self.figures.event_count += 1;
        let data = data.unwrap_or_default();
        let names = ["source", "type", "tag", "href", "payload", "plugin"];
        let [source, interaction, tag, href, payload, plugin] = fields(data, names);
        let mut active = false;
        if kind == Some(INCREMENTAL) {
            // Sources: 1 mouse move, 2 mouse interaction, 3 scroll, 4 resize, 5 input,
            // 6 touch move, 7 media, 12 drag. The numbers are small and whole.
            let whole = |value: Option<&str>| {
                let value = value.and_then(number).filter(|value| value.fract() == 0.0);
                value.map_or(-1, |value| value as i64)
            };
            let source = whole(source);
            active = matches!(source, 1..=7 | 12);
            // Click, context menu, double click and touch end.
            let clicked = source == 2 && matches!(whole(interaction), 2 | 3 | 4 | 9);
            self.figures.click_count += u32::from(clicked);
            self.figures.keypress_count += u32::from(source == 5);
            self.figures.mouse_activity_count += u32::from(matches!(source, 1 | 2 | 6));
        }
        let tag = tag.filter(|_| kind == Some(CUSTOM)).and_then(string);
        active |= tag.as_deref() == Some("$user_activity");
        self.activity.push(Activity { timestamp, active });

        if self.first_url.is_empty() && tag.as_deref() != Some("$json_ld") {
            let trimmed = |href: Option<&str>| {
                let href = string(href?)?.trim().to_owned();
                (!href.is_empty()).then_some(href)
            };
            let inner = || fields(payload.unwrap_or_default(), ["href"])[0];
            if let Some(mut url) = trimmed(href).or_else(|| trimmed(inner())) {
                cut(&mut url, MAX_URL_UNITS);
                self.first_url = url;
            }
        }
        let is_console = || plugin.and_then(string).as_deref() == Some("rrweb/console@1");
        if with_logs && kind == Some(PLUGIN) && is_console() {
            self.console(payload.unwrap_or_default(), timestamp);
        }
    }

    fn console(&mut self, payload: &str, timestamp: i64) {
        // Not as a `Value`, which can be 20 times larger than its text.
        let [level, parts] = fields(payload, ["level", "payload"]);
        let level = level.and_then(string);
        let (level, count) = match level.as_deref() {
            Some("warn" | "countReset") => ("warn", &mut self.figures.console_warn_count),
            Some("error" | "assert") => ("error", &mut self.figures.console_error_count),
            _ => ("info", &mut self.figures.console_log_count),
        };
        *count += 1;
        let mut message = String::new();
        let parts = parts.unwrap_or_default();
        // posthog-ios sends the text itself, not a list of its parts.
        let text = parts.starts_with('"').then_some(parts);
        for part in items(parts).chain(text) {
            let Some(mut part) = string(part).filter(|part| !part.is_empty()) else {
                continue;
            };
            cut(&mut part, MAX_LOG_UNITS);
            if !message.is_empty() {
                message.push(' ');
            }
            message.push_str(&part);
        }
        self.console_logs.push(ConsoleLog {
            timestamp,
            level,
            message,
        });
    }

    /// Only for searching, so the same text is stored once per upload. Returns how many
    /// others are left out.
    pub fn limit_logs(&mut self) -> usize {
        let mut seen = std::collections::HashSet::new();
        let mut first = |log: &ConsoleLog| seen.insert((log.level, log.message.clone()));
        self.console_logs.retain(|log| first(log));
        let count = self.console_logs.len();
        self.console_logs.truncate(MAX_LOGS);
        count - self.console_logs.len()
    }
}

/// A user is active from an active event until 5 seconds pass without another one.
const ACTIVITY_THRESHOLD_MS: i64 = 5000;

/// Calls `add` with pieces of active time and the index that belongs to the event at
/// which each piece ends. The sum is what PostHog gets for all events together.
pub fn active_time(events: &mut [(Activity, usize)], mut add: impl FnMut(usize, u64)) {
    events.sort_by_key(|(event, _)| event.timestamp);
    let mut current = None;
    // Of the current segment.
    let (mut duration, mut owner) = (0, 0);
    let (mut last_active, mut previous) = (0, 0);
    // Counts as 1 ms, to tell it from no activity at all.
    let is_moment = |current: Option<bool>, duration: u64| current == Some(true) && duration == 0;
    for (event, index) in events.iter() {
        let starts = match current {
            None => true,
            Some(false) => event.active,
            Some(true) => last_active + ACTIVITY_THRESHOLD_MS < event.timestamp,
        };
        if event.active {
            last_active = event.timestamp;
        }
        if starts {
            if is_moment(current, duration) {
                add(owner, 1);
            }
            (current, duration, owner) = (Some(event.active), 0, *index);
        } else if current == Some(true) {
            let piece = event.timestamp.abs_diff(previous);
            duration += piece;
            add(*index, piece);
        }
        previous = event.timestamp;
    }
    if is_moment(current, duration) {
        add(owner, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn read_value(items: &Value) -> Upload {
        read(&items.to_string(), "w", 0, true).unwrap()
    }

    #[test]
    fn counts_as_posthog() {
        let click =
            |kind: i64| json!({"type": 3, "timestamp": 5, "data": {"source": 2, "type": kind}});
        let source = |source: i64| json!({"type": 3, "timestamp": 5, "data": {"source": source}});
        let clicks: Vec<_> = (0..=10).map(click).collect();
        let figures = read_value(&json!(clicks)).figures;
        assert_eq!((figures.click_count, figures.mouse_activity_count), (4, 11));
        assert_eq!((figures.event_count, figures.keypress_count), (11, 0));
        let sources: Vec<_> = (0..=16).map(source).collect();
        let upload = read_value(&json!(sources));
        assert_eq!(upload.figures.keypress_count, 1);
        assert_eq!(upload.figures.mouse_activity_count, 3);
        let active = upload.activity.iter().enumerate().filter(|(_, a)| a.active);
        let active: Vec<_> = active.map(|(source, _)| source).collect();
        assert_eq!(active, [1, 2, 3, 4, 5, 6, 7, 12]);
        // The same numbers in other types of events mean something else.
        let other = json!([{"type": 5, "timestamp": 5, "data": {"source": 2, "type": 2, "tag": "x"}},
            {"type": 5, "timestamp": 5, "data": {"tag": "$user_activity"}}, {"timestamp": 5}]);
        let upload = read_value(&other);
        assert_eq!(
            upload.figures,
            Figures {
                event_count: 3,
                ..Figures::default()
            }
        );
        assert_eq!(upload.activity.iter().filter(|a| a.active).count(), 1);
    }

    #[test]
    fn finds_the_first_url() {
        let url = |data: Value| {
            read_value(&json!([{"type": 5, "timestamp": 1, "data": data},
            {"type": 4, "timestamp": 1, "data": {"href": " https://b "}}]))
            .first_url
        };
        assert_eq!(
            url(json!({"tag": "$pageview", "payload": {"href": "https://a"}})),
            "https://a"
        );
        assert_eq!(
            url(json!({"tag": "$json_ld", "payload": {"href": "https://a"}})),
            "https://b"
        );
        assert_eq!(url(json!({"href": 7, "payload": [1]})), "https://b");
        assert_eq!(url(json!("packed")), "https://b");
        assert_eq!(url(json!({"href": "x".repeat(5000)})).len(), 4096);
    }

    #[test]
    fn reads_console_logs() {
        let log = |level: &str, parts: Value| {
            json!({"type": 6, "timestamp": 9,
            "data": {"plugin": "rrweb/console@1", "payload": {"level": level, "payload": parts}}})
        };
        let items = json!([
            log("log", json!(["\"a\"", 3, "", null, "\u{0}b"])),
            log("log", json!(["\"a\"", "\u{0}b"])),
            log("countReset", json!("no list")),
            log("warn", json!({"no": "text"})),
            log("assert", json!(["x".repeat(4000)])),
            log("other", json!([]))
        ]);
        let mut upload = read_value(&items);
        let figures = upload.figures;
        let counts = (
            figures.console_log_count,
            figures.console_warn_count,
            figures.console_error_count,
        );
        assert_eq!(counts, (3, 2, 1));
        assert_eq!(upload.limit_logs(), 0);
        let logs: Vec<_> = upload
            .console_logs
            .iter()
            .map(|l| (l.level, l.message.as_str()))
            .collect();
        let long = "x".repeat(2999);
        assert_eq!(
            logs,
            [
                ("info", "\"a\" \0b"),
                ("warn", "no list"),
                ("warn", ""),
                ("error", &long),
                ("info", "")
            ]
        );
        let without = read(&items.to_string(), "w", 0, false).unwrap();
        assert_eq!(
            (
                without.figures.console_log_count,
                without.console_logs.len()
            ),
            (0, 0)
        );
        let half = r#"[{"type":6,"timestamp":1,"data":{"plugin":"rrweb/console@1","payload":{"payload":["\ud83d"]}}}]"#;
        assert_eq!(
            read(half, "w", 0, true).unwrap().console_logs[0].message,
            "\u{fffd}"
        );
    }

    #[test]
    fn events_are_stored_as_they_came() {
        let binary = r#"{"cv":"2024-10","type":2,"data":"\u001f\u008b\u0000é\ud83d\"]","n":1e400,"timestamp": 1.5,"n":2}"#;
        let json = format!(
            "[{binary},\n{{\"timestamp\":0}},{{\"timestamp\":\"3\"}},3,{{\"type\":4,\r\n\"timestamp\":1e300}},{{\"timestamp\":\n7}}]"
        );
        let upload = read(&json, "w\"\n", 0, true).unwrap();
        let expected = format!("[\"w\\\"\\n\",{binary}]\n[\"w\\\"\\n\",{{\"timestamp\": 7}}]\n");
        assert_eq!(String::from_utf8(upload.lines).unwrap(), expected);
        assert_eq!((upload.skipped, upload.figures.event_count), (4, 2));
        assert_eq!((upload.first_timestamp, upload.last_timestamp), (1, 7));
        assert_eq!(read("[]", "w", 0, true), Err(Unusable::Empty));
        let without_time = read("[{\"timestamp\":-1}]", "w", 0, true);
        assert_eq!(without_time, Err(Unusable::Empty));
    }

    /// 40,000 events and a window of 1,024 characters that JSON writes as 6 each.
    #[test]
    fn what_is_repeated_has_a_limit() {
        let items = format!("[{}{{}}]", "{\"timestamp\":1},".repeat(40_000));
        let window = "\0".repeat(1024);
        assert_eq!(read(&items, &window, 0, true), Err(Unusable::TooLarge));
        assert!(read(&items, "w", 0, true).unwrap().lines.len() < 2 * items.len());
        let log = |n: usize| {
            json!({"type": 6, "timestamp": 1, "data": {"plugin": "rrweb/console@1",
                "payload": {"payload": [n.to_string()]}}})
        };
        let logs: Vec<_> = (0..MAX_LOGS + 5).map(log).collect();
        let mut upload = read_value(&json!(logs));
        assert_eq!(upload.limit_logs(), 5);
        assert_eq!(upload.console_logs.len(), MAX_LOGS);
    }

    #[test]
    fn a_wrong_clock_is_corrected() {
        let minute = 60_000;
        let skew = |sent: i64| clock_skew(Some(sent * 1000), 0) / minute;
        assert_eq!(
            [skew(149), skew(150), skew(-150), skew(-151)],
            [0, 5, 0, -5]
        );
        assert_eq!(clock_skew(None, 5), 0);
        let json =
            r#"[{"timestamp":600001,"data":{"timestamp":600001}},{"data":0,"timestamp":600002.5}]"#;
        let upload = read(json, "w", 5 * minute, true).unwrap();
        let expected = "[\"w\",{\"timestamp\":300001,\"data\":{\"timestamp\":600001}}]\n[\"w\",{\"data\":0,\"timestamp\":300002.5}]\n";
        assert_eq!(String::from_utf8(upload.lines).unwrap(), expected);
        assert_eq!(
            (upload.first_timestamp, upload.last_timestamp),
            (300_001, 300_002)
        );
    }

    /// The cases of PostHog's own test.
    #[test]
    fn active_time_is_that_of_posthog() {
        let time = |events: &[(i64, bool)]| {
            let mut events: Vec<_> = events
                .iter()
                .enumerate()
                .map(|(index, (timestamp, active))| {
                    (
                        Activity {
                            timestamp: *timestamp,
                            active: *active,
                        },
                        index,
                    )
                })
                .collect();
            let mut sum = 0;
            active_time(&mut events, |_, piece| sum += piece);
            sum
        };
        assert_eq!(time(&[]), 0);
        assert_eq!(time(&[(1000, false), (2000, false)]), 0);
        assert_eq!(time(&[(1000, true)]), 1);
        assert_eq!(time(&[(1000, true), (2000, true), (3000, true)]), 2000);
        assert_eq!(
            time(&[(1000, true), (2100, false), (6001, true), (7001, true)]),
            2100
        );
        assert_eq!(time(&[(3000, true), (1000, true), (2000, true)]), 2000);
        assert_eq!(
            time(&[
                (500, false),
                (1000, true),
                (1500, false),
                (2000, true),
                (2500, false),
                (3000, true)
            ]),
            2000
        );
        let quiet = [
            (1000, true),
            (2000, false),
            (3000, false),
            (4000, false),
            (5000, false),
            (6000, false),
            (6001, false),
        ];
        assert_eq!(time(&quiet), 5000);
    }

    #[test]
    fn active_time_goes_to_the_later_upload() {
        let at = |timestamp, index| {
            (
                Activity {
                    timestamp,
                    active: true,
                },
                index,
            )
        };
        let mut parts = [0; 3];
        let mut events = [at(1000, 0), at(1500, 0), at(3000, 1), at(20_000, 2)];
        active_time(&mut events, |index, piece| parts[index] += piece);
        assert_eq!(parts, [500, 1500, 1]);
    }
}
