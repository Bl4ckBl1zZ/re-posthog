//! JSON without a tree: a tree needs many times the memory of the text, and does not
//! keep the bytes as they are.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;

/// Any value that serde_json can read as a tree. [`RawValue`] accepts more: numbers
/// out of range and unpaired surrogates.
struct Valid;

impl<'de> Deserialize<'de> for Valid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Self)
    }
}

impl<'de> Visitor<'de> for Valid {
    type Value = Self;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        while map.next_entry::<Self, Self>()?.is_some() {}
        Ok(self)
    }
}

/// Checks the whole text, with serde_json's errors, up to `max_depth` levels.
pub fn check(text: &str, max_depth: usize) -> Result<(), serde_json::Error> {
    if depth(text) > max_depth {
        return Err(serde_json::Error::custom("recursion limit exceeded"));
    }
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    Valid::deserialize(&mut deserializer)?;
    deserializer.end()
}

/// How deep arrays and objects are nested. Uses no stack.
pub fn depth(text: &str) -> usize {
    let (mut depth, mut deepest) = (0_usize, 0);
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            b'"' => loop {
                match bytes.next() {
                    Some(b'\\') => {
                        bytes.next();
                    }
                    Some(b'"') | None => break,
                    Some(_) => {}
                }
            },
            _ => {}
        }
    }
    deepest
}

/// A string, borrowed if it has no escapes. `None` for other values.
pub fn string(raw: &RawValue) -> Option<Cow<'_, str>> {
    let inner = raw.get().strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('\\') {
        serde_json::from_str(raw.get()).ok().map(Cow::Owned)
    } else {
        Some(Cow::Borrowed(inner))
    }
}

pub fn is_null(raw: &RawValue) -> bool {
    raw.get() == "null"
}

pub fn is_object(raw: &RawValue) -> bool {
    raw.get().starts_with('{')
}

/// Calls `f` with each key, as written, and value of an object.
pub fn each<'a>(object: &'a RawValue, f: impl FnMut(&'a RawValue, &'a RawValue)) {
    struct Each<F>(F);

    impl<'de, F: FnMut(&'de RawValue, &'de RawValue)> Visitor<'de> for Each<F> {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object")
        }

        fn visit_map<A: MapAccess<'de>>(mut self, mut map: A) -> Result<(), A::Error> {
            while let Some((key, value)) = map.next_entry()? {
                (self.0)(key, value);
            }
            Ok(())
        }
    }

    let mut deserializer = serde_json::Deserializer::from_str(object.get());
    // Not an object: there is nothing to call.
    let _ = (&mut deserializer).deserialize_map(Each(f));
}

/// Builds the text of an object.
pub struct Object(String);

impl Object {
    pub fn with_capacity(bytes: usize) -> Self {
        let mut text = String::with_capacity(bytes + 2);
        text.push('{');
        Self(text)
    }

    /// `object` without the keys for which `drop` is true.
    pub fn copy(object: &RawValue, more: usize, mut drop: impl FnMut(&str) -> bool) -> Self {
        let mut found = false;
        each(object, |key, _| {
            found = found || string(key).is_some_and(|key| drop(&key));
        });
        let mut copy = Self::with_capacity(object.get().len() + more);
        if found {
            each(object, |key, value| {
                if !string(key).is_some_and(|key| drop(&key)) {
                    copy.entry(key.get(), value.get());
                }
            });
        } else {
            let inner = object.get().trim_end();
            let inner = inner.strip_prefix('{').unwrap_or(inner);
            let inner = inner.strip_suffix('}').unwrap_or(inner).trim();
            copy.0.push_str(inner);
        }
        copy
    }

    /// Both as JSON.
    pub fn entry(&mut self, key: &str, value: &str) {
        if self.0.len() > 1 {
            self.0.push(',');
        }
        self.0.push_str(key);
        self.0.push(':');
        self.0.push_str(value);
    }

    pub fn finish(mut self) -> Result<Box<RawValue>, serde_json::Error> {
        self.0.push('}');
        RawValue::from_string(self.0)
    }
}

/// `{...base, ...over}` as in JavaScript. A `base` that is not an object counts as
/// empty.
pub fn merge(base: &RawValue, over: &RawValue) -> Result<Box<RawValue>, serde_json::Error> {
    if !is_object(base) {
        return Ok(over.to_owned());
    }
    // With a huge number of keys, those of `base` stay too: the last one wins anyway.
    let mut keys = HashSet::new();
    each(over, |key, _| {
        if keys.len() < 10_000 {
            keys.extend(string(key));
        }
    });
    let mut merged = Object::copy(base, over.get().len(), |key| keys.contains(key));
    each(over, |key, value| merged.entry(key.get(), value.get()));
    merged.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(text: &str) -> &RawValue {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn objects_keep_their_bytes() {
        let object = raw(r#"{ "a" : 1.0, "\u0062":[ 1e400 ] , "c":"\ud83d"}"#);
        let mut same = Object::copy(object, 0, |_| false);
        same.entry("\"d\"", "2");
        let expected = r#"{"a" : 1.0, "\u0062":[ 1e400 ] , "c":"\ud83d","d":2}"#;
        assert_eq!(same.finish().unwrap().get(), expected);
        let without = Object::copy(object, 0, |key| key == "b");
        assert_eq!(without.finish().unwrap().get(), r#"{"a":1.0,"c":"\ud83d"}"#);
        let mut empty = Object::copy(raw("{ }"), 0, |_| false);
        empty.entry("\"x\"", "{}");
        assert_eq!(empty.finish().unwrap().get(), r#"{"x":{}}"#);
        let nested = Object::copy(raw(r#"{"a":{}}"#), 0, |_| false);
        assert_eq!(nested.finish().unwrap().get(), r#"{"a":{}}"#);
    }

    #[test]
    fn merging_prefers_the_second() {
        let both = |a, b| merge(raw(a), raw(b)).unwrap().get().to_owned();
        assert_eq!(both(r#"{"a":1,"b":2}"#, r#"{"b":3}"#), r#"{"a":1,"b":3}"#);
        assert_eq!(both("null", r#"{"b":3}"#), r#"{"b":3}"#);
        assert_eq!(both(r#"{"b":3}"#, "{}"), r#"{"b":3}"#);
    }

    #[test]
    fn depth_ignores_strings() {
        assert_eq!(depth(r#"{"a[[[\"[":[1,{"b":[]}],"c":{}}"#), 4);
        assert!(check(&"[".repeat(1_000_000), 128).is_err());
        assert!(check(&format!("{}{}", "[".repeat(256), "]".repeat(256)), 256).is_ok());
    }
}
