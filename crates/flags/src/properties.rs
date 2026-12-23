//! Reads what is stored about persons and groups. As values, small text takes up to a hundred
//! times its size, and anybody can store 640 KB of it. So only what flags look at is kept,
//! and what is still large needs a place.

use std::collections::{HashMap, HashSet};
use std::fmt;

use app_core::error::ApiError;
use app_core::json::weight;
use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::request::{self, MOST_MEMORY, Place, SMALL};

/// Why properties cannot be used now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// The memory for large requests is in use.
    Busy,
    /// They need more than all of it.
    TooLarge,
}

impl From<Unread> for ApiError {
    fn from(unread: Unread) -> Self {
        let detail = match unread {
            Unread::Busy => "The server has no memory for these properties now. Please try again.",
            Unread::TooLarge => "The properties that the flags use are too large to be read.",
        };
        Self::Unavailable(detail.into())
    }
}

/// The properties that flags look at, still as text.
#[derive(Debug, Default)]
pub struct Properties<'a> {
    found: Vec<(String, &'a RawValue)>,
}

impl<'a> Properties<'a> {
    /// Fails like reading all of it, also for a property that nobody looks at: then the
    /// answer is the same for everybody. Properties that are no object are none, as in PostHog.
    pub fn find(text: &'a str, used: &HashSet<String>) -> Result<Self, serde_json::Error> {
        let mut reader = serde_json::Deserializer::from_str(text);
        let found = if text.trim_start().starts_with('{') {
            reader.deserialize_map(Pick { used })?
        } else {
            Check.deserialize(&mut reader)?;
            Vec::new()
        };
        reader.end()?;
        Ok(Self { found })
    }

    /// By group type.
    pub fn of_groups(
        text: &'a str,
        used: &HashSet<String>,
    ) -> Result<HashMap<i32, Self>, serde_json::Error> {
        let groups: HashMap<i32, &RawValue> = serde_json::from_str(text)?;
        let groups = groups.into_iter();
        groups
            .map(|(index, raw)| Ok((index, Self::find(raw.get(), used)?)))
            .collect()
    }

    /// About the memory that they take as values. One person or group alone always fits.
    fn weight(&self) -> usize {
        let weights = self
            .found
            .iter()
            .map(|(key, raw)| key.len() + weight(raw.get()));
        weights.sum::<usize>().min(MOST_MEMORY)
    }

    /// Only with a [`place`].
    pub fn read(self) -> Result<Map<String, Value>, serde_json::Error> {
        let values = self.found.into_iter();
        values
            .map(|(key, raw)| Ok((key, serde_json::from_str(raw.get())?)))
            .collect()
    }
}

/// As if the database had not been able to answer.
pub fn unreadable(error: serde_json::Error) -> sqlx::Error {
    sqlx::Error::Decode(error.into())
}

/// Before they are read. Keep it as long as the values. Nobody waits for one: the texts of all
/// who wait would fill the memory as well.
pub fn place<'a, 'b: 'a>(
    all: impl IntoIterator<Item = &'a Properties<'b>>,
) -> Result<Place, Unread> {
    let sum: usize = all.into_iter().map(Properties::weight).sum();
    // One that needs everything may still have a few small ones next to it.
    if sum > MOST_MEMORY + SMALL {
        return Err(Unread::TooLarge);
    }
    request::take(sum).ok_or(Unread::Busy)
}

struct Pick<'u> {
    used: &'u HashSet<String>,
}

impl<'de> Visitor<'de> for Pick<'_> {
    type Value = Vec<(String, &'de RawValue)>;

    fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = Vec::new();
        while let Some(key) = map.next_key_seed(Key { used: self.used })? {
            match key {
                Some(key) => found.push((key, map.next_value()?)),
                None => map.next_value_seed(Check)?,
            }
        }
        Ok(found)
    }
}

/// Copies a key only if it is used.
struct Key<'u> {
    used: &'u HashSet<String>,
}

impl<'de> DeserializeSeed<'de> for Key<'_> {
    type Value = Option<String>;

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<Self::Value, D::Error> {
        from.deserialize_str(self)
    }
}

impl Visitor<'_> for Key<'_> {
    type Value = Option<String>;

    fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("a key")
    }

    fn visit_str<E>(self, key: &str) -> Result<Self::Value, E> {
        Ok(self.used.contains(key).then(|| key.to_owned()))
    }
}

/// Reads a value and keeps nothing. Unlike `IgnoredAny`, it fails wherever a [`Value`] would: for
/// numbers out of range and for deep nesting.
struct Check;

impl<'de> DeserializeSeed<'de> for Check {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, from: D) -> Result<(), D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Check {
    type Value = ();

    fn expecting(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("any value")
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<(), A::Error> {
        while items.next_element_seed(Check)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_key_seed(Check)?.is_some() {
            map.next_value_seed(Check)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    fn used() -> HashSet<String> {
        ["a", "b\n", ""].map(str::to_owned).into()
    }

    #[test]
    fn finds_what_is_used_and_fails_like_reading_everything() {
        let deep = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
        let texts = [
            r#"{"a": [1, {"c": 2}], "c": {"a": 3}, "b\n": null, "": "x"}"#.to_owned(),
            r#"{"c": 1e999}"#.into(),
            r#"{"c": [{"d": -1e999}]}"#.into(),
            r#"{"a": 1e999, "c": 1}"#.into(),
            r#"{"c": "1e999", "a": 1e308}"#.into(),
            format!(r#"{{"c": {}}}"#, deep(100)),
            format!(r#"{{"c": {}}}"#, deep(200)),
            format!(r#"{{"a": {}}}"#, deep(100)),
            format!(r#"{{"a": {}}}"#, deep(200)),
            "{}".into(),
            "[1, 2]".into(),
            "[1e999]".into(),
            "null".into(),
            r#""{""#.into(),
            "{} {}".into(),
            r#"{"c": 1"#.into(),
        ];
        for text in &texts {
            let all = serde_json::from_str::<Value>(text).map(|all| {
                let mut all = all.as_object().cloned().unwrap_or_default();
                all.retain(|key, _| used().contains(key));
                all
            });
            let found = Properties::find(text, &used()).and_then(Properties::read);
            assert_eq!(found.ok(), all.ok(), "{text}");
        }
    }

    #[test]
    fn groups() {
        let text = json!({"0": {"a": 1, "c": 2}, "3": {"c": 1}, "4": 5}).to_string();
        let groups = Properties::of_groups(&text, &used()).unwrap();
        assert_eq!(groups.len(), 3);
        let first = groups.into_iter().find(|(index, _)| *index == 0).unwrap().1;
        assert_eq!(Value::from(first.read().unwrap()), json!({"a": 1}));
        assert!(Properties::of_groups(r#"{"0": {"c": 1e999}}"#, &used()).is_err());
    }

    #[test]
    fn the_weight_is_that_of_what_is_used() {
        let tiny = vec![json!({"": 0}); 80_000];
        let (a, c) = (
            json!({"a": tiny}).to_string(),
            json!({"c": tiny}).to_string(),
        );
        let find = |text| Properties::find(text, &used()).unwrap();
        assert_eq!(find(&c).weight(), 0);
        assert!(find(&a).weight() > 50 << 20);
        assert_eq!(place([&find(&a), &find(&a)]).unwrap_err(), Unread::TooLarge);
        // Not in use by another test of this process, which would be another error.
        if let Ok(place) = place([&find(&a)]) {
            assert!(place.is_some());
        }
        assert!(place([&find(&c)]).unwrap().is_none());
    }
}
