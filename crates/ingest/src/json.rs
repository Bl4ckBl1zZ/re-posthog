//! JSON objects whose values stay as the client wrote them.
//!
//! Only the values that a rule looks at are parsed. The rest is copied, so numbers
//! keep their digits and large properties cost little.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use app_core::event::read_properties;
use app_core::persons::Properties;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;
use serde_json::value::RawValue;

/// ClickHouse cannot read text that nests more than about 1,000 levels.
const MAX_DEPTH: usize = 500;

/// An object with raw values, in the order of the client. A key that comes twice
/// has its last value, as in JavaScript; ClickHouse would read the first.
#[derive(Debug, Default)]
pub struct Object<'a> {
    /// `None` is a removed key.
    entries: Vec<(Cow<'a, str>, Option<Cow<'a, str>>)>,
    index: HashMap<Cow<'a, str>, usize>,
}

impl<'a> Object<'a> {
    /// `json` must have been through [`clean`].
    pub fn parse(json: &'a str) -> Result<Self, serde_json::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Object<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Object<'de>, A::Error> {
                let mut object = Object::default();
                while let Some(Key(key)) = map.next_key()? {
                    let value: &'de RawValue = map.next_value()?;
                    let deep = value.get().len() > MAX_DEPTH && depth(value.get()) > MAX_DEPTH;
                    object.set_raw(key, if deep { "null" } else { value.get() });
                }
                Ok(object)
            }
        }
        let mut deserializer = serde_json::Deserializer::from_str(json);
        let object = deserializer.deserialize_map(Entries)?;
        deserializer.end()?;
        Ok(object)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries[*self.index.get(key)?].1.as_deref()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// The text, if the value is a string.
    pub fn text(&self, key: &str) -> Option<String> {
        let raw = self.get(key).filter(|raw| raw.starts_with('"'))?;
        serde_json::from_str(raw).ok()
    }

    pub fn set_raw(&mut self, key: impl Into<Cow<'a, str>>, json: impl Into<Cow<'a, str>>) {
        let (key, json) = (key.into(), json.into());
        if let Some(&at) = self.index.get(&key) {
            self.entries[at].1 = Some(json);
        } else {
            self.index.insert(key.clone(), self.entries.len());
            self.entries.push((key, Some(json)));
        }
    }

    pub fn set_text(&mut self, key: impl Into<Cow<'a, str>>, text: &str) {
        self.set_raw(key, quoted(text));
    }

    pub fn remove(&mut self, key: &str) {
        if let Some(&at) = self.index.get(key) {
            self.entries[at].1 = None;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let entries = self.entries.iter();
        entries.filter_map(|(key, value)| Some((&**key, value.as_deref()?)))
    }

    pub fn write(&self, out: &mut String) {
        out.push('{');
        for (n, (key, value)) in self.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            out.push_str(&quoted(key));
            out.push(':');
            out.push_str(value);
        }
        out.push('}');
    }

    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    pub fn to_properties(&self) -> Properties {
        let parse = |(key, raw): (&str, &str)| (key.to_owned(), parse(raw));
        self.iter().map(parse).collect()
    }
}

/// Never fails, see [`read_properties`].
fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| {
        let object = RawValue::from_string(format!("{{\"value\":{raw}}}"));
        let object = object.map(|object| read_properties(&object));
        object
            .unwrap_or_default()
            .remove("value")
            .unwrap_or_default()
    })
}

struct Key<'a>(Cow<'a, str>);

impl<'de> serde::Deserialize<'de> for Key<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text;
        impl<'de> Visitor<'de> for Text {
            type Value = Key<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a key")
            }

            fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Key<'de>, E> {
                Ok(Key(text.into()))
            }

            fn visit_str<E>(self, text: &str) -> Result<Key<'de>, E> {
                Ok(Key(text.to_owned().into()))
            }
        }
        deserializer.deserialize_str(Text)
    }
}

/// As a JSON string.
pub fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

/// False for what JavaScript treats as false.
pub fn is_truthy(raw: Option<&str>) -> bool {
    match raw {
        None | Some("null" | "false" | "\"\"") => false,
        Some(raw) if raw.starts_with(['-', '0']) => raw.parse::<f64>().is_ok_and(|n| n != 0.0),
        Some(_) => true,
    }
}

/// What `String(value)` gives in JavaScript.
pub fn js_string(raw: &str) -> String {
    match raw.as_bytes().first() {
        Some(b'"') => serde_json::from_str(raw).unwrap_or_default(),
        Some(b'{') => "[object Object]".into(),
        Some(b'[') => {
            let items: Vec<&RawValue> = serde_json::from_str(raw).unwrap_or_default();
            let items = items.iter().map(|item| match item.get() {
                "null" => String::new(),
                item => js_string(item),
            });
            items.collect::<Vec<_>>().join(",")
        }
        Some(b'-' | b'0'..=b'9') => js_number(raw),
        _ => raw.into(),
    }
}

/// The text of a number as in JavaScript: `1.0` is `1`.
fn js_number(raw: &str) -> String {
    match raw.parse::<f64>() {
        Ok(n) if raw.contains(['.', 'e', 'E']) && n.abs() < 1e21 => n.to_string(),
        _ => raw.into(),
    }
}

/// Replaces what ClickHouse cannot read: half surrogate pairs and numbers beyond the
/// range of a double. One of them would make all properties of the event
/// unreadable. Capture refuses both, so this normally only looks.
pub fn clean(json: &str) -> Cow<'_, str> {
    let bytes = json.as_bytes();
    let mut out = String::new();
    let mut copied = 0;
    let mut at = 0;
    let mut in_string = false;
    let escape = |at: usize| -> Option<u32> {
        let hex = json.get(at..at + 6)?.strip_prefix("\\u")?;
        u32::from_str_radix(hex, 16).ok()
    };
    while at < bytes.len() {
        let mut bad = None;
        match bytes[at] {
            b'"' => in_string = !in_string,
            b'\\' if in_string => match escape(at) {
                Some(0xd800..=0xdbff) => {
                    if matches!(escape(at + 6), Some(0xdc00..=0xdfff)) {
                        at += 11;
                    } else {
                        bad = Some((6, "\\ufffd"));
                    }
                }
                Some(0xdc00..=0xdfff) => bad = Some((6, "\\ufffd")),
                Some(_) => at += 5,
                None => at += 1,
            },
            b'0'..=b'9' if !in_string => {
                let number = |b: &u8| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-');
                let length = bytes[at..].iter().take_while(|b| number(b)).count();
                let digits = &json[at..at + length];
                if (length > 300 || digits.contains(['e', 'E']))
                    && digits.parse::<f64>().is_ok_and(f64::is_infinite)
                {
                    // A minus sign belongs to it.
                    at -= usize::from(at > 0 && bytes[at - 1] == b'-');
                    let length = length + usize::from(bytes[at] == b'-');
                    bad = Some((length, "null"));
                } else {
                    at += length - 1;
                }
            }
            _ => {}
        }
        if let Some((length, replacement)) = bad {
            out.push_str(&json[copied..at]);
            out.push_str(replacement);
            at += length;
            copied = at;
        } else {
            at += 1;
        }
    }
    if copied == 0 {
        return json.into();
    }
    out.push_str(&json[copied..]);
    out.into()
}

fn depth(json: &str) -> usize {
    let (mut now, mut most, mut in_string, mut escaped) = (0usize, 0, false, false);
    for byte in json.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = in_string,
            b'"' => in_string = !in_string,
            b'{' | b'[' if !in_string => {
                now += 1;
                most = most.max(now);
            }
            b'}' | b']' if !in_string => now = now.saturating_sub(1),
            _ => {}
        }
    }
    most
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn untouched_values_keep_their_text() {
        let json = r#"{"n":12345678901234567890.10,"a":"\u0000\u001f","o":{"x":[1, 2]},"é":"é"}"#;
        let mut object = Object::parse(json).unwrap();
        assert_eq!(object.to_json(), json);
        object.remove("a");
        object.set_text("b", "x\"\0");
        assert_eq!(
            object.to_json(),
            r#"{"n":12345678901234567890.10,"o":{"x":[1, 2]},"é":"é","b":"x\"\u0000"}"#
        );
    }

    #[test]
    fn the_last_of_two_equal_keys_wins() {
        let object = Object::parse(r#"{"a":1,"b":2,"\u0061":3}"#).unwrap();
        assert_eq!(object.to_json(), r#"{"a":3,"b":2}"#);
    }

    #[test]
    fn cleans_what_clickhouse_cannot_read() {
        for (json, cleaned) in [
            (r#"{"a":"\ud83d"}"#, r#"{"a":"\ufffd"}"#),
            (r#"{"a":"\ude00x\ud83dy"}"#, r#"{"a":"\ufffdx\ufffdy"}"#),
            (r#"{"\uD83D":1}"#, r#"{"\ufffd":1}"#),
            (r#"{"a":1e400,"b":-1e400}"#, r#"{"a":null,"b":null}"#),
            // These are fine.
            (r#"{"a":"\ud83e\udd94"}"#, r#"{"a":"\ud83e\udd94"}"#),
            (r#"{"a":"\\ud83d 1e400"}"#, r#"{"a":"\\ud83d 1e400"}"#),
            (r#"{"a":[1e30,-0.5]}"#, r#"{"a":[1e30,-0.5]}"#),
        ] {
            assert_eq!(clean(json), cleaned);
        }
        let long = format!(r#"{{"a":-{}}}"#, "9".repeat(400));
        assert_eq!(clean(&long), r#"{"a":null}"#);
    }

    #[test]
    fn too_deep_values_go_and_the_rest_stays() {
        let deep = format!(r#"{{"a":{}{},"b":1}}"#, "[".repeat(2000), "]".repeat(2000));
        assert_eq!(
            Object::parse(&deep).unwrap().to_json(),
            r#"{"a":null,"b":1}"#
        );
        // Too deep for the parser, but not for ClickHouse.
        let deep = format!(r#"{{"a":{}{},"b":1}}"#, "[".repeat(200), "]".repeat(200));
        let object = Object::parse(&deep).unwrap();
        assert_eq!(object.to_json(), deep);
        let properties = object.to_properties();
        assert!(properties["a"].is_array() && properties["b"] == 1);
    }

    #[test]
    fn javascript_rules() {
        for raw in ["null", "false", "\"\"", "0", "-0", "0.0"] {
            assert!(!is_truthy(Some(raw)), "{raw}");
        }
        for raw in ["true", "\"0\"", "0.5", "-1", "7", "[]", "{}"] {
            assert!(is_truthy(Some(raw)), "{raw}");
        }
        for (raw, text) in [("1.0", "1"), ("7", "7"), ("1.5", "1.5"), ("null", "null")] {
            assert_eq!(js_string(raw), text);
        }
        assert_eq!(js_string(r#""a\"b""#), "a\"b");
        assert_eq!(js_string("{}"), "[object Object]");
        assert_eq!(js_string(r#"[1,"a",null]"#), "1,a,");
    }

    fn json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            any::<f64>().prop_map(Value::from),
            any::<String>().prop_map(Value::from),
        ];
        leaf.prop_recursive(3, 20, 5, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..5).prop_map(Value::from),
                prop::collection::btree_map(any::<String>(), inner, 0..5)
                    .prop_map(|map| Value::Object(map.into_iter().collect())),
            ]
        })
    }

    proptest! {
        #[test]
        fn valid_json_is_left_alone(
            map in prop::collection::btree_map(any::<String>(), json(), 0..8)
        ) {
            let text = Value::Object(map.into_iter().collect()).to_string();
            prop_assert_eq!(clean(&text), text.as_str());
            prop_assert_eq!(Object::parse(&text).unwrap().to_json(), text);
        }
    }
}
