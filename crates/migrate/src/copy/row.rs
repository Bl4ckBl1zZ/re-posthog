//! Reads the fields of a row of the source, which came as JSON.

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// A row of the source. Fields that an older version does not have read as null.
pub struct Old(pub Map<String, Value>);

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// As Postgres reads it into a `bytea`.
pub fn bytes(bytes: &[u8]) -> Value {
    json!(format!("\\x{}", hex(bytes)))
}

pub fn sha256(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

impl Old {
    /// JSON text of a row. Postgres keeps numbers above 1e308, which we cannot: they become
    /// text, and the second value is true.
    pub fn read(text: &str) -> Option<(Self, bool)> {
        if let Ok(row) = serde_json::from_str(text) {
            return Some((Self(row), false));
        }
        let row = serde_json::from_str(&without_huge_numbers(text)).ok()?;
        Some((Self(row), true))
    }

    pub fn get(&self, name: &str) -> &Value {
        self.0.get(name).unwrap_or(&Value::Null)
    }

    /// The value, or `instead` if it is null.
    pub fn or(&self, name: &str, instead: Value) -> Value {
        match self.get(name) {
            Value::Null => instead,
            value => value.clone(),
        }
    }

    pub fn is(&self, name: &str) -> bool {
        self.get(name).as_bool().unwrap_or(false)
    }

    pub fn number(&self, name: &str) -> Option<i64> {
        self.get(name).as_i64()
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.get(name).as_str().filter(|text| !text.is_empty())
    }

    pub fn list(&self, name: &str) -> &[Value] {
        self.get(name).as_array().map_or(&[], Vec::as_slice)
    }

    /// The first of the fields that holds text.
    pub fn any_text(&self, names: &[&str]) -> &str {
        let mut found = names.iter().filter_map(|name| self.text(name));
        found.next().unwrap_or_default()
    }

    /// The first of the fields with a time. Without any it is 1970: it must be the same in
    /// the next run.
    pub fn time(&self, names: &[&str]) -> Value {
        let mut found = names.iter().map(|name| self.get(name));
        let found = found.find(|value| !value.is_null());
        found.cloned().unwrap_or(json!("1970-01-01T00:00:00Z"))
    }

    pub fn moment(&self, name: &str) -> Option<DateTime<Utc>> {
        self.text(name)?.parse().ok()
    }

    /// The key of the row as text, for findings.
    pub fn id(&self, name: &str) -> String {
        plain(self.get(name))
    }
}

/// Text without quotes, everything else as JSON.
pub fn plain(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn without_huge_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_text, mut escaped) = (false, false);
    let mut number = String::new();
    let end = |number: &mut String, out: &mut String| {
        let huge = number.parse::<f64>().is_ok_and(f64::is_infinite);
        if huge {
            out.push('"');
        }
        out.push_str(number);
        if huge {
            out.push('"');
        }
        number.clear();
    };
    for c in text.chars() {
        if in_text {
            out.push(c);
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_text = false,
                _ => {}
            }
        } else if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E') {
            // The `e` in `true` ends up here too, and is written as it was.
            number.push(c);
        } else {
            end(&mut number, &mut out);
            in_text = c == '"';
            out.push(c);
        }
    }
    end(&mut number, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn huge_numbers_become_text() {
        let huge = format!("1{}", "0".repeat(400));
        let text = format!(r#"{{"a": {huge}, "b": "\"{huge}", "c": [true, false, -1.5e3]}}"#);
        let (row, changed) = Old::read(&text).unwrap();
        assert!(changed);
        assert_eq!(row.get("a"), &json!(huge));
        assert_eq!(row.get("b"), &json!(format!("\"{huge}")));
        assert_eq!(row.get("c"), &json!([true, false, -1500.0]));
        assert!(!Old::read("{}").unwrap().1);
        assert!(Old::read(&"[".repeat(300)).is_none());
    }
}
