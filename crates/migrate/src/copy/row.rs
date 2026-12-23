//! Reads the fields of a row of the source, which came as JSON.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

/// A row of the source. Fields that an older version does not have read as null.
pub struct Old(pub Map<String, Value>);

/// Properties of a person or a group. Everybody who knows the public token can send them, so
/// there is always something to copy.
#[derive(Debug, Default, PartialEq)]
pub struct Sent {
    pub properties: Map<String, Value>,
    /// A number above 1e308 is text.
    pub is_huge: bool,
    /// A property that has more levels than we can read is its JSON as text.
    pub is_deep: bool,
}

impl Sent {
    /// None if it is no JSON object.
    pub fn read(text: &str) -> Option<Self> {
        // As deep as in a row, so that copy and verify say the same about each value.
        let within = |text: &str| Old::read(&format!(r#"{{"row":{text}}}"#));
        if let Some((row, is_huge)) = within(text) {
            let properties = row.get("row").as_object()?.clone();
            return Some(Self {
                properties,
                is_huge,
                is_deep: false,
            });
        }
        let mut sent = Self::default();
        // This does not look into the values, however deep they are.
        let fields: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
        for (name, raw) in fields {
            let value = if let Some((row, is_huge)) = within(&format!(r#"{{"value":{raw}}}"#)) {
                sent.is_huge |= is_huge;
                row.get("row")["value"].clone()
            } else {
                sent.is_deep = true;
                json!(raw.get())
            };
            sent.properties.insert(name, value);
        }
        Some(sent)
    }
}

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

    /// The same for a row with properties in this field, which are read as [`Sent`].
    pub fn read_with(text: &str, field: &str) -> Option<(Self, Sent)> {
        let mut fields: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
        let sent = match fields.remove(field) {
            Some(raw) if raw.get().starts_with('{') => Sent::read(raw.get())?,
            _ => Sent::default(),
        };
        let (row, _) = Self::read(&serde_json::to_string(&fields).ok()?)?;
        Some((row, sent))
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
    fn properties_that_are_too_deep_become_text() {
        let nested = |levels: usize| "[".repeat(levels) + "]".repeat(levels).as_str();
        let huge = format!("1{}", "0".repeat(400));
        let deep = nested(5000);
        let properties = format!(r#"{{"a": {deep}, "b": {huge}, "c": {{"d": [1, "x"]}}}}"#);
        let sent = Sent::read(&properties).unwrap();
        assert!(sent.is_deep && sent.is_huge);
        let wanted = json!({"a": deep, "b": huge, "c": {"d": [1, "x"]}});
        assert_eq!(Value::Object(sent.properties), wanted);
        let row = format!(r#"{{"id": 7, "properties": {properties}, "is_deleted": false}}"#);
        let (old, sent) = Old::read_with(&row, "properties").unwrap();
        assert_eq!((old.number("id"), old.is("is_deleted")), (Some(7), false));
        assert_eq!(Value::Object(sent.properties), wanted);
        assert!(Sent::read("[1]").is_none());
        // Alone and in a row the same ones become text, and none that a row could hold before.
        let mut all = Vec::new();
        for levels in 100..140 {
            let properties = format!(r#"{{"a": {}}}"#, nested(levels));
            let row = format!(r#"{{"id": 7, "properties": {properties}}}"#);
            let alone = Sent::read(&properties).unwrap();
            let (_, within) = Old::read_with(&row, "properties").unwrap();
            assert_eq!(alone, within);
            assert_eq!(alone.is_deep, Old::read(&row).is_none(), "{levels}");
            let stored = Value::Object(alone.properties).to_string();
            assert!(serde_json::from_str::<Value>(&stored).is_ok());
            all.push(alone.is_deep);
        }
        assert!(!all[0] && all[39]);
    }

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
