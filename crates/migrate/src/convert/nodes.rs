//! Checks query JSON against PostHog's own schema, of which `posthog-query-schema.json`
//! is an excerpt. The query crate has the real types; here only names, types and
//! allowed values matter, so that every difference gets a note with its place.

use std::collections::HashSet;
use std::sync::LazyLock;

use serde_json::{Map, Value};

use super::fields::{free_key, is_blank, join, to_bool, to_int, to_number};
use super::properties::{check_supported, clean_leaf, is_group};
use super::{LostLook, Notes};

static SCHEMA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("posthog-query-schema.json")).unwrap_or_default()
});

/// Looks of insights that nothing here draws, by the object of the schema and its key:
///
/// - `what`: the words for it.
/// - `same`: values that look the same as here, so nothing is lost.
/// - `only_with`: another key of the same object without which PostHog does not use it.
///
/// The page of an insight reads the same file. Whoever builds one of them deletes its line.
static LOST_LOOKS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../web/src/features/insights/lost-looks.json"
    ))
    .unwrap_or_default()
});

fn lost_look(owner: &str, key: &str, object: &Map<String, Value>) -> Option<LostLook> {
    let look: &'static Value = LOST_LOOKS.get(owner)?.get(key)?;
    let value = object.get(key).filter(|value| !is_blank(value))?;
    let is_same = look["same"]
        .as_array()
        .is_some_and(|same| same.contains(value));
    let is_used = look["only_with"]
        .as_str()
        .is_none_or(|other| object.get(other) == Some(&Value::Bool(true)));
    (!is_same && is_used).then(|| LostLook {
        what: look["what"].as_str().unwrap_or_default(),
        key: format!("{owner}.{key}"),
    })
}

pub fn definition(name: &str) -> &'static Value {
    &SCHEMA["definitions"][name]
}

pub fn is_known_kind(kind: &str) -> bool {
    SCHEMA["nodeKinds"]
        .as_array()
        .is_some_and(|kinds| kinds.iter().any(|k| k == kind))
}

pub fn enum_values(name: &str) -> Vec<&'static str> {
    definition(name)["enum"]
        .as_array()
        .map(|values| values.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The words of PostHog's schema, and older ones. Only these are written out in notes,
/// as any other word can be a customer's data.
static KNOWN: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let older = "events actions min max static-cohort dynamic-cohort precalculated-cohort \
                 behavioral flag performed_event performed_event_multiple \
                 performed_event_first_time performed_event_sequence performed_event_regularly \
                 stopped_performing_event restarted_performing_event \
                 computed_as decimal_places include_custom_events local_path_cleaning_filters \
                 max_edge_weight mean_retention_calculation min_edge_weight path_replacements \
                 paths_hogql_expression show_label_on_series show_labels_on_series show_mean \
                 show_percent_stack_view y_axis_scale_type";
    let mut known: HashSet<&str> = older.split_whitespace().collect();
    let mut open = vec![&SCHEMA["definitions"], &SCHEMA["nodeKinds"]];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(map) => {
                known.extend(map.get("const").and_then(Value::as_str));
                let names = map.get("properties").and_then(Value::as_object);
                known.extend(names.into_iter().flatten().map(|(name, _)| name.as_str()));
                for (key, value) in map {
                    if key == "enum" || value.is_object() || value.is_array() {
                        open.push(value);
                    }
                }
            }
            Value::Array(items) => {
                known.extend(items.iter().filter_map(Value::as_str));
                open.extend(items);
            }
            _ => {}
        }
    }
    known
});

pub fn is_known(word: &str) -> bool {
    KNOWN.contains(word)
}

/// A stored word in a message, if it is one of ours.
pub fn quoted(word: &str) -> String {
    if is_known(word) {
        format!("`{word}`")
    } else {
        "this word".to_owned()
    }
}

/// A wrong value in one of these only changes how a chart looks.
fn is_cosmetic(owner: &str, key: &str) -> bool {
    let wrapper = matches!(
        owner,
        "InsightVizNode" | "DataVisualizationNode" | "DataTableNode"
    );
    let prefix = [
        "show",
        "legend",
        "xAxis",
        "yAxis",
        "aggregationAxis",
        "annotations",
        "metric",
    ];
    (wrapper && key != "source")
        || matches!(
            key,
            "chartStyle"
                | "resultCustomizations"
                | "resultCustomizationBy"
                | "goalLines"
                | "tags"
                | "decimalPlaces"
                | "minDecimalPlaces"
                | "layout"
                | "hiddenLegendBreakdowns"
                | "dataColorTheme"
                | "custom_name"
                | "name"
                | "label"
                | "cohort_name"
        )
        || (key != "metricVariables" && prefix.iter().any(|p| key.starts_with(p)))
}

/// The same for a key that is not in the schema, also as it was written before 2024.
fn is_old_look(owner: &str, key: &str) -> bool {
    // These two chose what is calculated.
    if matches!(key, "shown_as" | "showMean") {
        return false;
    }
    let camel = camel(key);
    camel.starts_with("hiddenLegend") || is_cosmetic(owner, &camel)
}

/// `total_intervals` is `totalIntervals`.
pub fn camel(key: &str) -> String {
    let mut camel = String::new();
    for part in key.split('_') {
        let mut letters = part.chars();
        match letters.next() {
            Some(first) if !camel.is_empty() => camel.push(first.to_ascii_uppercase()),
            Some(first) => camel.push(first),
            None => {}
        }
        camel.push_str(letters.as_str());
    }
    camel
}

/// Checks `value` against a definition and gives a note for each difference. Cleans
/// property filters, unless that is done, and turns numbers stored as text into numbers
/// on the way.
pub fn check(value: &mut Value, name: &str, path: &str, cleaned: bool, notes: &mut Notes) {
    let mut walker = Walker {
        notes,
        cleaned,
        strict: name.ends_with("Query"),
        cosmetic: false,
    };
    walker.named(value, name, path);
}

struct Walker<'a> {
    notes: &'a mut Notes,
    cleaned: bool,
    /// PostHog refuses a query with a key it does not know (`extra="forbid"`).
    strict: bool,
    cosmetic: bool,
}

impl Walker<'_> {
    fn bad(&mut self, path: &str, message: impl Into<String>) {
        if self.cosmetic {
            self.notes.unused(path, message);
        } else {
            self.notes.block(path, message);
        }
    }

    fn named(&mut self, value: &mut Value, name: &str, path: &str) {
        if name == "AnyPropertyFilter" {
            if is_group(value) {
                return self.bad(path, "a group where only a filter is possible");
            }
            if self.cleaned || clean_leaf(value, "event", path, self.notes) {
                // The engine knows these, and says when one asks for more than it can.
                if value["type"] != "behavioral" {
                    check_supported(value, path, self.notes);
                }
            }
            if !value.is_object() {
                return;
            }
        }
        self.walk(value, definition(name), name, path);
    }

    fn walk(&mut self, value: &mut Value, schema: &Value, owner: &str, path: &str) {
        if let Some(name) = schema["$ref"].as_str() {
            return self.named(value, name.trim_start_matches("#/definitions/"), path);
        }
        if let Some(options) = schema["anyOf"].as_array().or(schema["oneOf"].as_array()) {
            return match self.pick(value, options, owner) {
                Some(option) => self.walk(value, option, owner, path),
                None => self.bad(path, "unexpected value"),
            };
        }
        if !self.has_type(value, &schema["type"], path) {
            return self.bad(path, "value of an unexpected type");
        }
        if let Some(allowed) = schema["enum"].as_array()
            && !allowed.contains(value)
        {
            let word = quoted(value.as_str().unwrap_or_default());
            return self.bad(path, format!("{word} is not possible here"));
        }
        if schema.get("const").is_some_and(|c| c != value) {
            return self.bad(path, "unexpected value");
        }
        if let (Some(least), Some(n)) = (schema["minimum"].as_f64(), value.as_f64())
            && n < least
        {
            return self.bad(path, "number too small");
        }
        match value {
            Value::Array(items) => {
                if schema["maxItems"]
                    .as_u64()
                    .is_some_and(|max| items.len() as u64 > max)
                {
                    self.bad(path, "too many entries");
                }
                if let Some(of) = schema.get("items") {
                    let of_filters = is_filter(of);
                    let mut place = 0;
                    items.retain_mut(|item| {
                        // The place where it was stored.
                        let path = format!("{path}[{place}]");
                        place += 1;
                        // As `clean_list` does it for the old forms.
                        if of_filters && is_empty_filter(item) {
                            self.notes.changed(&path, "empty filter left out");
                            return false;
                        }
                        self.walk(item, of, owner, &path);
                        true
                    });
                }
            }
            Value::Object(map) => {
                for key in schema["required"].as_array().into_iter().flatten() {
                    let key = key.as_str().unwrap_or_default();
                    // PostHog fills in the operator and accepts a missing one.
                    if map.get(key).is_none_or(Value::is_null) {
                        if (owner, key) == ("HogQLVariable", "variableId") {
                            let message = "missing, the variable is found by its `code_name`";
                            self.notes.unused(&join(path, key), message);
                            continue;
                        }
                        self.bad(&join(path, key), "missing");
                    }
                }
                let looks = map.keys().filter_map(|key| lost_look(owner, key, map));
                self.notes.looks.extend(looks);
                let others = schema.get("additionalProperties");
                let keys: Vec<_> = map.keys().cloned().collect();
                for (i, (key, value)) in map.iter_mut().enumerate() {
                    let of = schema["properties"].get(key);
                    let path = match (of, others) {
                        (Some(_), _) => join(path, key),
                        (None, Some(Value::Object(_))) => format!("{path}[key {i}]"),
                        _ => free_key(path, &keys, key),
                    };
                    if let ("date_from" | "date_to", Value::String(date)) = (key.as_str(), &*value)
                    {
                        check_date(date, &path, self.notes);
                    }
                    match (of, others) {
                        // PostHog reads null as missing.
                        (Some(_), _) if value.is_null() => {}
                        (Some(of), _) => {
                            let before = self.cosmetic;
                            self.cosmetic |= is_cosmetic(owner, key);
                            self.walk(value, of, owner, &path);
                            self.cosmetic = before;
                        }
                        (None, Some(Value::Bool(false)))
                            if self.strict
                                && !is_blank(value)
                                && key != "output_format"
                                && !is_old_look(owner, key) =>
                        {
                            let message = "unknown key, and PostHog refuses a query with one";
                            self.bad(&path, message);
                        }
                        (None, Some(Value::Bool(false))) => {
                            self.notes.unused(&path, "unknown key, kept and not used");
                        }
                        (None, Some(of @ Value::Object(_))) => self.walk(value, of, owner, &path),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether the JSON type fits. Text that holds a number or a boolean is converted.
    fn has_type(&mut self, value: &mut Value, wanted: &Value, path: &str) -> bool {
        let wanted: Vec<&str> = match wanted {
            Value::String(one) => vec![one],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => return true,
        };
        if wanted.iter().any(|t| is_type(value, t)) {
            return true;
        }
        let converted = match (&wanted[..], &*value) {
            (["integer"], Value::String(_) | Value::Number(_)) => to_int(value).map(Value::from),
            (["number", ..], Value::String(_)) => to_number(value),
            (["boolean", ..], Value::String(_)) => to_bool(value).map(Value::from),
            _ => None,
        };
        let Some(converted) = converted else {
            return false;
        };
        *value = converted;
        self.notes
            .changed(path, "stored as another type, corrected");
        true
    }

    /// The branch of an `anyOf` that the value is meant to be.
    fn pick<'s>(&mut self, value: &Value, options: &'s [Value], owner: &str) -> Option<&'s Value> {
        let fitting: Vec<&Value> = options.iter().filter(|o| fits(value, o)).collect();
        if fitting.len() < 2 {
            return fitting.first().copied();
        }
        let valid = |option: &Value| {
            let mut notes = Notes::default();
            let mut walker = Walker {
                notes: &mut notes,
                cleaned: self.cleaned,
                strict: self.strict,
                cosmetic: false,
            };
            walker.walk(&mut value.clone(), option, owner, "");
            notes.list.is_empty()
        };
        fitting
            .iter()
            .copied()
            .find(|o| valid(o))
            .or(fitting.first().copied())
    }
}

/// Whether an entry of a list can be a property filter, maybe among groups of them.
fn is_filter(schema: &Value) -> bool {
    let options = schema["anyOf"].as_array();
    schema["$ref"] == "#/definitions/AnyPropertyFilter"
        || options.is_some_and(|options| options.iter().any(is_filter))
}

/// A row in the editor that nobody has filled in.
fn is_empty_filter(value: &Value) -> bool {
    let fields = value.as_object();
    value.is_null() || fields.is_some_and(|fields| fields.values().all(Value::is_null))
}

fn is_type(value: &Value, name: &str) -> bool {
    match name {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}

/// A quick look: the JSON type, and the `kind` or `type` that tells objects apart.
fn fits(value: &Value, option: &Value) -> bool {
    if let Some(name) = option["$ref"].as_str() {
        let name = name.trim_start_matches("#/definitions/");
        return match name {
            "AnyPropertyFilter" => value.is_object() && !is_group(value),
            "PropertyGroupFilter" | "PropertyGroupFilterValue" => is_group(value),
            _ => fits(value, definition(name)),
        };
    }
    if let Some(options) = option["anyOf"].as_array().or(option["oneOf"].as_array()) {
        return options.iter().any(|o| fits(value, o));
    }
    let type_fits = match &option["type"] {
        Value::String(name) => is_type(value, name),
        Value::Array(names) => names
            .iter()
            .filter_map(Value::as_str)
            .any(|n| is_type(value, n)),
        _ => true,
    };
    type_fits
        && ["kind", "type"].iter().all(|key| {
            let of = &option["properties"][key];
            match (of.get("const"), of["enum"].as_array(), value.get(key)) {
                (Some(wanted), _, Some(found)) => wanted == found,
                (None, Some(allowed), Some(found)) => allowed.contains(found),
                _ => true,
            }
        })
}

/// A note for text that is no date.
pub fn check_date(text: &str, path: &str, notes: &mut Notes) {
    if !is_date(text) {
        let message = "not a date that we know. PostHog reads the current time, or only a part of \
                       it; kept";
        notes.unused(path, message);
    }
}

/// What `relative_date_parse` reads as a whole: `-7d`, `mStart`, or an ISO date.
fn is_date(text: &str) -> bool {
    if text.is_empty() || text == "all" {
        return true;
    }
    let relative = text.strip_prefix('-').unwrap_or(text);
    let relative = relative.trim_start_matches(|c: char| c.is_ascii_digit());
    let unit = relative
        .strip_suffix("Start")
        .or(relative.strip_suffix("End"));
    let unit = unit.unwrap_or(relative);
    if unit.len() == 1 && unit.contains(|c: char| "hdwmqyHDWMQYsS".contains(c)) {
        return true;
    }
    // Also without leading zeros.
    let (day, time) = match text.find(['T', ' ']) {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, "00:00"),
    };
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
        && time.starts_with(|c: char| c.is_ascii_digit())
        && time
            .chars()
            .all(|c| c.is_ascii_digit() || ":.+-Z".contains(c))
}
