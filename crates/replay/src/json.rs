//! Finds values in JSON text without changing or copying them. The text has valid
//! syntax: it was a `RawValue`. `serde_json` is not used on whole events, because it
//! refuses some of what browsers send, such as half surrogate pairs.

use app_core::event::read_properties;
use serde_json::value::RawValue;

fn string_end(bytes: &[u8], mut at: usize) -> usize {
    at += 1;
    while at < bytes.len() && bytes[at] != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    (at + 1).min(bytes.len())
}

/// Index after the value that starts at `at`. Uses no recursion, so depth is free.
fn value_end(bytes: &[u8], mut at: usize) -> usize {
    let mut depth = 0_usize;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => at = string_end(bytes, at),
            b'{' | b'[' => {
                depth += 1;
                at += 1;
            }
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                at += 1;
            }
            _ if depth > 0 => {
                at += 1;
                continue;
            }
            _ => {
                let part = |byte: &u8| !b",]} \t\r\n".contains(byte);
                return at + bytes[at..].iter().take_while(|byte| part(byte)).count();
            }
        }
        if depth == 0 {
            return at;
        }
    }
    bytes.len()
}

fn next_part(bytes: &[u8], mut at: usize) -> usize {
    while at < bytes.len() && b" \t\r\n,:".contains(&bytes[at]) {
        at += 1;
    }
    at
}

/// The values directly inside an array or object. In an object, keys and values
/// take turns.
struct Parts<'a> {
    json: &'a str,
    at: usize,
}

impl<'a> Iterator for Parts<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let bytes = self.json.as_bytes();
        let start = next_part(bytes, self.at);
        if start >= bytes.len() || matches!(bytes[start], b']' | b'}') {
            return None;
        }
        self.at = value_end(bytes, start);
        Some(&self.json[start..self.at])
    }
}

/// The items of an array. Nothing if it is something else.
pub fn items(json: &str) -> impl Iterator<Item = &str> {
    let json = json.trim_start();
    let at = if json.starts_with('[') { 1 } else { json.len() };
    Parts { json, at }
}

/// The values of some keys of an object. As in JavaScript, the last one counts if a
/// key is there twice.
pub fn fields<'a, const N: usize>(json: &'a str, names: [&str; N]) -> [Option<&'a str>; N] {
    let mut found = [None; N];
    if !json.starts_with('{') {
        return found;
    }
    let mut parts = Parts { json, at: 1 };
    while let (Some(key), Some(value)) = (parts.next(), parts.next()) {
        let key = &key[1..key.len() - 1];
        let unescaped = key.contains('\\').then(|| string(&json_string(key)));
        let key = unescaped.as_ref().map_or(Some(key), |key| key.as_deref());
        if let Some(index) = names.iter().position(|name| Some(*name) == key) {
            found[index] = Some(value);
        }
    }
    found
}

fn json_string(escaped: &str) -> String {
    format!("\"{escaped}\"")
}

/// Infinite for numbers that are too large.
pub fn number(json: &str) -> Option<f64> {
    let first = *json.as_bytes().first()?;
    let is_number = first == b'-' || first.is_ascii_digit();
    is_number.then(|| json.parse().ok()).flatten()
}

/// Half surrogate pairs become U+FFFD.
pub fn string(json: &str) -> Option<String> {
    if !json.starts_with('"') {
        return None;
    }
    serde_json::from_str(json).ok().or_else(|| {
        let object = RawValue::from_string(format!("{{\"a\":{json}}}")).ok()?;
        match read_properties(&object).remove("a") {
            Some(serde_json::Value::String(text)) => Some(text),
            _ => None,
        }
    })
}

/// The first `units` UTF-16 units, as `substring` in JavaScript.
pub fn cut(text: &mut String, units: usize) {
    if text.len() <= units {
        return;
    }
    let mut left = units;
    let end = text.char_indices().find(|(_, character)| {
        let size = character.len_utf16();
        let fits = size <= left;
        left = left.saturating_sub(size);
        !fits
    });
    if let Some((end, _)) = end {
        text.truncate(end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::{Value, json};

    #[test]
    fn finds_values_in_odd_json() {
        let json =
            r#" [ {"a" : "x\"]}" , "b":[1,{"c":"\\"}],"n":-1e400,"a":"\ud83d"} , 7,"",[],null ] "#;
        let found: Vec<_> = items(json).collect();
        assert_eq!(found.len(), 5);
        assert_eq!(found[1..], ["7", "\"\"", "[]", "null"]);
        let [a, b, n, none] = fields(found[0], ["a", "b", "n", "x"]);
        assert_eq!((a, b), (Some(r#""\ud83d""#), Some(r#"[1,{"c":"\\"}]"#)));
        assert_eq!(string(a.unwrap()).unwrap(), "\u{fffd}");
        assert_eq!(number(n.unwrap()), Some(f64::NEG_INFINITY));
        assert_eq!(none, None);
        let [escaped] = fields(r#"{"\u0061b":1,"\ud83d":2}"#, ["ab"]);
        assert_eq!(escaped, Some("1"));
        assert_eq!(
            items("{}").count() + items("[]").count() + items("3").count(),
            0
        );
        assert_eq!(fields("[1]", ["a"]), [None]);
        let deep = "[".repeat(100_000) + &"]".repeat(100_000);
        assert_eq!(items(&deep).next().unwrap().len(), 199_998);
    }

    #[test]
    fn cuts_at_utf16_units() {
        for (text, units, expected) in [
            ("abc", 2, "ab"),
            ("a😀b", 2, "a"),
            ("a😀b", 3, "a😀"),
            ("é", 1, "é"),
        ] {
            let mut text = text.to_owned();
            cut(&mut text, units);
            assert_eq!(text, expected);
        }
    }

    fn any_json() -> impl Strategy<Value = Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            any::<f64>().prop_map(Value::from),
            ".*".prop_map(Value::from),
        ];
        leaf.prop_recursive(5, 60, 6, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
                prop::collection::btree_map(".*", inner, 0..6).prop_map(|map| json!(map)),
            ]
        })
    }

    proptest! {
        #[test]
        fn agrees_with_serde(values in prop::collection::vec(any_json(), 0..5), pretty: bool) {
            let array = Value::from(values.clone());
            let text = if pretty { serde_json::to_string_pretty(&array) } else { serde_json::to_string(&array) };
            let text = text.unwrap();
            let found: Vec<Value> = items(&text).map(|item| serde_json::from_str(item).unwrap()).collect();
            let again: Value = serde_json::from_str(&text).unwrap();
            prop_assert_eq!(&Value::from(found), &again);
            for (item, value) in items(&text).zip(again.as_array().unwrap()) {
                for (key, value) in value.as_object().into_iter().flatten() {
                    let [found] = fields(item, [key.as_str()]);
                    let found: Value = serde_json::from_str(found.unwrap()).unwrap();
                    prop_assert_eq!(&found, value);
                }
            }
        }
    }
}
