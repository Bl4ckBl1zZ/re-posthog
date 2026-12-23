//! Stored JSON that `serde_json` cannot hold as it is. Postgres and PostHog keep numbers of
//! any size, and nest without a limit.

use serde_json::Value;
use serde_json::value::RawValue;
use sqlx::postgres::{PgTypeInfo, PgValueRef};
use sqlx::types::Json;
use sqlx::{Decode, Postgres, Type};

/// Reads JSON text. Numbers above 1e308 become text with the same digits, which filters
/// understand too, and then the second value is true. None if it nests more than 128 levels.
pub fn read(text: &str) -> Option<(Value, bool)> {
    if let Ok(value) = serde_json::from_str(text) {
        return Some((value, false));
    }
    let value = serde_json::from_str(&without_huge_numbers(text, "")).ok()?;
    Some((value, true))
}

/// About the memory that JSON text takes once it is read, without reading it. Small values take
/// many times their text. A list with one value has space for four, and an object with one field at
/// least 640 bytes.
#[must_use]
pub fn weight(text: &str) -> usize {
    let (mut values, mut lists, mut objects) = (1, 0, 0);
    let (mut in_text, mut escaped) = (false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = in_text,
            b'"' => in_text = !in_text,
            b',' | b':' | b'[' | b'{' if !in_text => {
                values += 1;
                lists += usize::from(byte == b'[');
                objects += usize::from(byte == b'{');
            }
            _ => {}
        }
    }
    text.len() + values * 64 + lists * 128 + objects * 640
}

/// The memory that properties in one answer may take as values. Clients wrote them, so they can
/// have any shape. Usual answers need a small part of it.
#[derive(Debug)]
pub struct Room(usize);

impl Default for Room {
    fn default() -> Self {
        Self(96 << 20)
    }
}

impl Room {
    /// Takes the room for this JSON text. `false`: there is not enough left, so it must not be
    /// read, and [`too_large`] is shown in its place. Smaller ones can still fit.
    #[must_use]
    pub fn takes(&mut self, text: &str) -> bool {
        let left = self.0.checked_sub(weight(text));
        self.0 = left.unwrap_or(self.0);
        left.is_some()
    }
}

/// What is shown for properties without [`Room`].
#[must_use]
pub fn too_large() -> Value {
    serde_json::json!({"$too_large_to_show": true})
}

/// Before the digits of a number in [`read_exact`]. A private character that no text has.
const NUMBER: &str = "\u{e000}number:";

/// Like [`read`], but such a number stays one: [`write_exact`] writes it as it was.
pub fn read_exact(text: &str) -> Option<(Value, bool)> {
    if let Ok(value) = serde_json::from_str(text) {
        return Some((value, false));
    }
    let value = serde_json::from_str(&without_huge_numbers(text, NUMBER)).ok()?;
    Some((value, true))
}

/// The JSON text of a value from [`read_exact`].
pub fn write_exact(value: &Value) -> String {
    let text = value.to_string();
    let mut parts = text.split(NUMBER);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let end = part.find('"').unwrap_or(part.len());
        let (number, rest) = part.split_at(end);
        // It is still a value of its own, and not a part of a text.
        if out.ends_with('"') && number.parse::<f64>().is_ok() && !rest.is_empty() {
            out.pop();
            out.push_str(number);
            out.push_str(&rest[1..]);
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Whether a value from [`read_exact`] has a number above 1e308.
pub fn has_huge_number(value: &Value) -> bool {
    match value {
        Value::String(text) => text.starts_with(NUMBER),
        Value::Array(list) => list.iter().any(has_huge_number),
        Value::Object(map) => map.values().any(has_huge_number),
        _ => false,
    }
}

fn without_huge_numbers(text: &str, before: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_text, mut escaped) = (false, false);
    let mut number = String::new();
    let end = |number: &mut String, out: &mut String| {
        let huge = number.parse::<f64>().is_ok_and(f64::is_infinite);
        if huge {
            out.push('"');
            out.push_str(before);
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

/// A `jsonb` column of which one row must not stop the reading of all others: see [`read`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    /// Null if it cannot be read.
    pub value: Value,
    /// It has a number above 1e308, which is text in `value`.
    pub is_huge: bool,
}

impl Type<Postgres> for Document {
    fn type_info() -> PgTypeInfo {
        <Json<Value> as Type<Postgres>>::type_info()
    }

    fn compatible(ty: &PgTypeInfo) -> bool {
        <Json<Value> as Type<Postgres>>::compatible(ty)
    }
}

impl<'r> Decode<'r, Postgres> for Document {
    fn decode(value: PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let Json(raw) = <Json<Box<RawValue>> as Decode<Postgres>>::decode(value)?;
        let (value, is_huge) = read(raw.get()).unwrap_or_default();
        Ok(Self { value, is_huge })
    }
}

impl From<Document> for Value {
    fn from(document: Document) -> Self {
        document.value
    }
}

/// None for null.
impl From<Document> for Option<Value> {
    fn from(document: Document) -> Self {
        Some(document.value).filter(|value| !value.is_null())
    }
}

/// Empty for anything else than a list.
impl From<Document> for Json<Vec<Value>> {
    fn from(document: Document) -> Self {
        match document.value {
            Value::Array(list) => Self(list),
            _ => Self(Vec::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn small_ones_fit_beside_one_that_is_too_large() {
        let mut room = Room::default();
        assert!(room.takes(r#"{"a":1}"#));
        // 1 MB of text.
        assert!(!room.takes(&format!("[{}]", vec![r#"{"":1}"#; 140_000].join(","))));
        assert!(room.takes(&json!({"a": "{:,".repeat(10_000_000)}).to_string()));
        assert!(!room.takes(&"[],".repeat(400_000)));
        assert!(room.takes(r#"{"a":1}"#));
        assert_eq!(too_large(), json!({"$too_large_to_show": true}));
    }

    #[test]
    fn huge_numbers_become_text() {
        let huge = format!("1{}", "0".repeat(400));
        let text = format!(r#"{{"a": {huge}, "b": "\"{huge}", "c": [true, false, -1.5e3]}}"#);
        let (value, changed) = read(&text).unwrap();
        assert!(changed);
        assert_eq!(value["a"], json!(huge));
        assert_eq!(value["b"], json!(format!("\"{huge}")));
        assert_eq!(value["c"], json!([true, false, -1500.0]));
        assert_eq!(read("[-1e999]").unwrap().0, json!(["-1e999"]));
        for fits in ["{}", "[1e308, -1e308, 5e-400, 18446744073709551616]"] {
            assert!(!read(fits).unwrap().1, "{fits}");
        }
        let (exact, changed) = read_exact(&text).unwrap();
        assert!(changed && has_huge_number(&exact) && !has_huge_number(&value));
        let written = write_exact(&exact);
        assert!(written.contains(&format!(r#""a":{huge},"#)), "{written}");
        assert_eq!(read_exact(&written).unwrap().0, exact);
        assert_eq!(write_exact(&value), value.to_string());
        assert_eq!(write_exact(&read_exact("[-1e999]").unwrap().0), "[-1e999]");
        assert!(read(&"[".repeat(300)).is_none());
        let deep = "[".repeat(300) + &"]".repeat(300);
        assert!(read(&deep).is_none());
    }
}
