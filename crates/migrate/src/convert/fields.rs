//! Reads the keys of a legacy object one by one. What is left at the end gets a note,
//! so no key can disappear silently.

use serde_json::{Map, Value};

use super::Notes;
use super::nodes::is_known;

/// Null, `""`, `[]` and `{}` say nothing, so leaving them out needs no note.
pub fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

pub fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// A path to a key that can be anything, such as a name that a customer chose. Only our
/// own words are written out.
pub fn free_key<'a>(path: &str, keys: impl IntoIterator<Item = &'a String>, key: &str) -> String {
    if is_known(key) {
        return join(path, key);
    }
    let index = keys.into_iter().position(|k| k == key).unwrap_or_default();
    format!("{path}[key {index}]")
}

/// Fields that cannot be read and may be left out: either they only change how
/// something looks, or PostHog's converter leaves them out as well (`clean_display`,
/// `_sampling_factor`, `_insight_type`, and `steps_to_expr` for the matching of a URL).
/// Any other field changes the numbers, so it blocks.
fn may_be_left_out(key: &str) -> bool {
    let looks = ["show_", "aggregation_axis_", "x_axis_", "y_axis_"];
    looks
        .iter()
        .any(|p| key.starts_with(p) && key != "show_mean")
        || matches!(
            key,
            "display"
                | "sampling_factor"
                | "shown_as"
                | "text_matching"
                | "href_matching"
                | "url_matching"
                | "layout"
                | "hidden_legend_keys"
                | "toggledLifecycles"
                | "decimal_places"
                | "min_decimal_places"
                | "name"
                | "custom_name"
        )
}

/// Filters came from URL parameters, so lists and objects can be JSON in a string
/// (`mixins`).
pub fn unpack(value: Value) -> Value {
    if let Value::String(s) = &value
        && s.trim_start().starts_with(['[', '{'])
        && let Ok(parsed @ (Value::Array(_) | Value::Object(_))) = serde_json::from_str(s)
        && !super::too_deep(&parsed)
    {
        return parsed;
    }
    value
}

/// `unpack` with a note.
pub fn unpack_noted(value: Value, path: &str, notes: &mut Notes) -> Value {
    let was_text = value.is_string();
    let value = unpack(value);
    if was_text && !value.is_string() {
        notes.changed(path, "was JSON in a string");
    }
    value
}

/// `str_to_bool` in `posthog/utils.py`.
pub fn to_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Number(n) if n.as_f64() == Some(1.0) => Some(true),
        Value::Number(n) if n.as_f64() == Some(0.0) => Some(false),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "y" | "yes" | "t" | "true" | "on" | "1" => Some(true),
            "n" | "no" | "f" | "false" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub fn to_int(value: &Value) -> Option<i64> {
    let from_float = |f: f64| (f.fract() == 0.0 && f.abs() < 9e15).then_some(f as i64);
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().and_then(from_float)),
        Value::String(s) => s
            .trim()
            .parse()
            .ok()
            .or_else(|| s.trim().parse().ok().and_then(from_float)),
        _ => None,
    }
}

/// Keeps whole numbers whole.
pub fn to_number(value: &Value) -> Option<Value> {
    if value.is_number() {
        return Some(value.clone());
    }
    if let Some(int) = to_int(value) {
        return Some(int.into());
    }
    let float: f64 = value.as_str()?.trim().parse().ok()?;
    serde_json::Number::from_f64(float).map(Value::Number)
}

pub struct Fields {
    map: Map<String, Value>,
    /// All keys that were there, for `free_key`.
    keys: Vec<String>,
    path: String,
}

impl Fields {
    pub fn new(map: Map<String, Value>, path: &str) -> Self {
        Self {
            keys: map.keys().cloned().collect(),
            map,
            path: path.to_owned(),
        }
    }

    pub fn at(&self, key: &str) -> String {
        join(&self.path, key)
    }

    /// The value of a key as it is, also when it is blank.
    pub fn raw(&mut self, key: &str) -> Option<Value> {
        self.map.remove(key)
    }

    /// For a field that cannot be read.
    fn unreadable(&self, notes: &mut Notes, key: &str, message: &str) {
        let path = self.at(key);
        if may_be_left_out(key) {
            notes.lossy(&path, format!("{message}, left out"));
        } else {
            notes.block(&path, format!("{message}, and it changes the result"));
        }
    }

    /// The value of a key, or `None` if it is missing or blank.
    pub fn take(&mut self, key: &str) -> Option<Value> {
        self.map.remove(key).filter(|v| !is_blank(v))
    }

    pub fn is_empty_text(&self, key: &str) -> bool {
        self.map.get(key).is_some_and(|v| v == "")
    }

    pub fn peek(&self, key: &str) -> Option<&Value> {
        self.map.get(key).filter(|v| !is_blank(v))
    }

    fn read<T: Into<Value> + Clone>(
        &mut self,
        notes: &mut Notes,
        key: &str,
        wanted: &str,
        convert: impl FnOnce(&Value) -> Option<T>,
    ) -> Option<T> {
        let value = self.take(key)?;
        let result = convert(&value);
        match &result {
            None => self.unreadable(notes, key, &format!("not {wanted}")),
            Some(new) if new.clone().into() != value => {
                notes.changed(
                    &self.at(key),
                    format!("stored as another type, now {wanted}"),
                );
            }
            Some(_) => {}
        }
        result
    }

    pub fn bool(&mut self, notes: &mut Notes, key: &str) -> Option<bool> {
        self.read(notes, key, "a boolean", to_bool)
    }

    pub fn int(&mut self, notes: &mut Notes, key: &str) -> Option<i64> {
        self.read(notes, key, "a whole number", to_int)
    }

    /// A whole number for which 0 means that it is not set.
    pub fn positive(&mut self, notes: &mut Notes, key: &str) -> Option<i64> {
        let number = self.int(notes, key)?;
        match number {
            0 => notes.changed(&self.at(key), "0 means not set, left out"),
            ..0 => self.unreadable(notes, key, "negative"),
            _ => return Some(number),
        }
        None
    }

    pub fn number(&mut self, notes: &mut Notes, key: &str) -> Option<Value> {
        self.read(notes, key, "a number", to_number)
    }

    pub fn text(&mut self, notes: &mut Notes, key: &str) -> Option<String> {
        self.read(notes, key, "text", |v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    }

    /// One of a fixed set of words. Upper and lower case are the same, since old
    /// versions wrote both.
    pub fn word(&mut self, notes: &mut Notes, key: &str, allowed: &[&str]) -> Option<String> {
        let value = self.take(key)?;
        let found = value
            .as_str()
            .and_then(|s| allowed.iter().find(|a| a.eq_ignore_ascii_case(s)));
        match found {
            Some(word) => {
                if value != **word {
                    notes.changed(&self.at(key), "upper and lower case corrected");
                }
                Some((*word).to_owned())
            }
            None => {
                self.unreadable(notes, key, "unknown value");
                None
            }
        }
    }

    pub fn list(&mut self, notes: &mut Notes, key: &str) -> Option<Vec<Value>> {
        let value = self.take(key)?;
        let was_text = value.is_string();
        match unpack(value) {
            Value::Array(items) => {
                if was_text {
                    notes.changed(&self.at(key), "was JSON in a string");
                }
                Some(items)
            }
            _ => {
                notes.block(&self.at(key), "not a list, so it cannot be read");
                None
            }
        }
    }

    pub fn text_list(&mut self, notes: &mut Notes, key: &str) -> Option<Vec<String>> {
        let items = self.list(notes, key)?;
        let count = items.len();
        let texts: Vec<_> = items
            .into_iter()
            .filter_map(|v| match v {
                Value::String(s) => Some(s),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect();
        if texts.len() < count {
            self.unreadable(notes, key, "has items that are not text");
        }
        Some(texts)
    }

    /// Gives a note for each key that nobody read.
    pub fn finish(self, notes: &mut Notes, no_effect: &[&str]) {
        for (key, value) in &self.map {
            if is_blank(value) {
                continue;
            }
            if no_effect.contains(&key.as_str()) {
                notes.changed(&self.at(key), "left out, it has no effect here");
            } else {
                let path = free_key(&self.path, &self.keys, key);
                notes.lossy(&path, "unknown key, left out");
            }
        }
    }
}

/// Sets a key unless there is no value for it.
pub fn put(map: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), value.into());
    }
}
