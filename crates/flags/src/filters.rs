//! Checks the filters that someone wants to store, with PostHog's rules and texts.
//! A document that passes is one that the evaluator and every SDK can read.

use std::collections::{BTreeSet, HashSet};

use app_core::error::ApiError;
use app_core::json::weight;
use serde::de::IgnoredAny;
use serde_json::{Map, Value, json};

use crate::matching::{self, Operator, PatternError};
use crate::{dates, model, turns};

/// As in PostHog.
const MAX_BYTES: usize = 512 * 1024;
/// Once they are read. Lists with a hundred thousand values fit. Empty objects would take
/// 250 times their text.
const MAX_WEIGHT: usize = 16 << 20;
/// `serde_json` reads no deeper documents.
const MAX_DEPTH: usize = 100;
/// About the memory for the compiled patterns that somebody saves in one flag: three of
/// the largest that PostHog accepts. Imported flags may have more, see `model`.
const MAX_PATTERNS: usize = 32 << 20;
/// Would read as another answer than a variant. A flag that has one keeps it.
const RESERVED_VARIANTS: [&str; 4] = ["null", "", "true", "false"];
/// What PostHog stores for the variants `true` and `false`.
const VARIANT_SENTINELS: [&str; 2] = ["$true", "$false"];

const OPERATORS: &[&str] = &[
    "exact",
    "is_not",
    "icontains",
    "not_icontains",
    "icontains_multi",
    "not_icontains_multi",
    "starts_with",
    "not_starts_with",
    "ends_with",
    "not_ends_with",
    "regex",
    "not_regex",
    "gt",
    "gte",
    "lt",
    "lte",
    "semver_gt",
    "semver_gte",
    "semver_lt",
    "semver_lte",
    "semver_eq",
    "semver_neq",
    "semver_tilde",
    "semver_caret",
    "semver_wildcard",
    "is_set",
    "is_not_set",
    "is_date_exact",
    "is_date_after",
    "is_date_before",
    "in",
    "not_in",
    "flag_evaluates_to",
];

#[derive(Clone, Copy)]
enum Kind {
    Any,
    Bool,
    Int32,
    Int64,
    Percentage,
    Text {
        max: usize,
        blank: bool,
    },
    /// Text, or a number that becomes text.
    Key,
    Operator,
    OneOf(&'static [&'static str]),
    Object(&'static [Field]),
    List {
        of: &'static [Field],
        empty: bool,
    },
    Payloads,
}

#[derive(Clone, Copy, PartialEq)]
enum Presence {
    Required,
    Optional,
    Nullable,
    /// Absent and null become an empty list.
    List,
}

type Field = (&'static str, Presence, Kind);

use Presence::{Nullable, Optional, Required};

const TEXT: Kind = Kind::Text {
    max: usize::MAX,
    blank: true,
};

const FILTERS: &[Field] = &[
    (
        "groups",
        Optional,
        Kind::List {
            of: CONDITION,
            empty: true,
        },
    ),
    ("multivariate", Nullable, Kind::Object(MULTIVARIATE)),
    ("aggregation_group_type_index", Nullable, Kind::Int32),
    ("payloads", Nullable, Kind::Payloads),
    ("feature_enrollment", Nullable, Kind::Bool),
    ("holdout", Nullable, Kind::Object(HOLDOUT)),
    ("early_exit", Nullable, Kind::Bool),
];
const CONDITION: &[Field] = &[
    (
        "properties",
        Presence::List,
        Kind::List {
            of: PROPERTY,
            empty: true,
        },
    ),
    ("rollout_percentage", Nullable, Kind::Percentage),
    ("variant", Nullable, TEXT),
    ("aggregation_group_type_index", Nullable, Kind::Int32),
    ("description", Nullable, TEXT),
    ("sort_key", Nullable, Kind::Any),
    ("exposure_frozen", Nullable, Kind::Bool),
    ("exposure_frozen_cohort", Nullable, Kind::Int64),
];
const PROPERTY: &[Field] = &[
    ("key", Required, Kind::Key),
    ("value", Nullable, Kind::Any),
    (
        "type",
        Required,
        Kind::OneOf(&["person", "cohort", "group", "flag"]),
    ),
    ("operator", Nullable, Kind::Operator),
    ("group_type_index", Nullable, Kind::Int32),
    ("negation", Nullable, Kind::Bool),
    ("cohort_name", Nullable, TEXT),
    ("group_key_names", Nullable, Kind::Any),
    ("label", Nullable, TEXT),
];
const MULTIVARIATE: &[Field] = &[(
    "variants",
    Required,
    Kind::List {
        of: VARIANT,
        empty: false,
    },
)];
const VARIANT: &[Field] = &[
    (
        "key",
        Required,
        Kind::Text {
            max: 400,
            // Only of a flag that has it, see `check_reserved`.
            blank: true,
        },
    ),
    ("name", Nullable, TEXT),
    ("rollout_percentage", Required, Kind::Percentage),
    ("description", Nullable, TEXT),
];
const HOLDOUT: &[Field] = &[
    ("id", Required, Kind::Int64),
    ("exclusion_percentage", Required, Kind::Percentage),
];

fn problem(code: &'static str, path: &str, message: impl AsRef<str>) -> ApiError {
    let detail = match path {
        "" => message.as_ref().to_owned(),
        path => format!("{path}: {}", message.as_ref()),
    };
    ApiError::Invalid {
        code,
        detail,
        attr: Some("filters".into()),
    }
}

/// The document as it is stored: known keys only, in PostHog's one form.
/// `stored` is what the flag has now. Its patterns are not refused again.
pub fn check(filters: &Map<String, Value>, stored: Option<&Value>) -> Result<Value, ApiError> {
    if filters.contains_key("version") {
        let message = "filters.version is reserved. Remove it from the request.";
        return Err(problem("reserved_config_version", "", message));
    }
    if filters
        .values()
        .any(|value| !model::depth_within(value, MAX_DEPTH))
    {
        return Err(problem(
            "invalid_input",
            "",
            "Feature flag filters are nested too deeply.",
        ));
    }
    check_size(filters)?;
    let mut filters = object(filters, FILTERS, "")?;
    filters.entry("groups").or_insert_with(|| json!([]));
    share_aggregation(&mut filters);
    check_variants(&filters)?;
    let known = stored.map(patterns).unwrap_or_default();
    check_conditions(&filters, &known)?;
    check_size(&filters)?;
    Ok(Value::Object(filters))
}

/// [`check`] on a thread where it may take long, since it compiles patterns.
pub async fn check_apart(
    filters: Map<String, Value>,
    stored: Option<Value>,
) -> Result<Value, ApiError> {
    let turn = turns::check(turns::are_large(filters.values())).await?;
    let check = move || {
        let _turn = turn;
        check(&filters, stored.as_ref())
    };
    tokio::task::spawn_blocking(check)
        .await
        .map_err(ApiError::internal)?
}

fn check_size(filters: &Map<String, Value>) -> Result<(), ApiError> {
    let text = serde_json::to_string(filters).map_err(ApiError::internal)?;
    let size = text.len();
    if size <= MAX_BYTES {
        if weight(&text) <= MAX_WEIGHT {
            return Ok(());
        }
        let message = "Feature flag filters have too many small values. Use fewer of them.";
        return Err(problem("invalid_input", "", message));
    }
    let message = format!(
        "Feature flag filters exceed maximum size of {} KB. Current size: {} KB. \
         Please simplify conditions or reduce payload sizes.",
        MAX_BYTES / 1024,
        size.div_ceil(1024)
    );
    Err(problem("invalid_input", "", message))
}

fn at(path: &str, name: &str) -> String {
    match path {
        "" => name.to_owned(),
        path => format!("{path}.{name}"),
    }
}

fn object(
    from: &Map<String, Value>,
    fields: &[Field],
    path: &str,
) -> Result<Map<String, Value>, ApiError> {
    let mut result = Map::new();
    for &(name, presence, kind) in fields {
        let path = at(path, name);
        let value = match (from.get(name), presence) {
            (Some(Value::Null) | None, Presence::List) => json!([]),
            (None, Required) => {
                return Err(problem("required", &path, "This field is required."));
            }
            (None, _) => continue,
            (Some(Value::Null), Nullable) => Value::Null,
            (Some(Value::Null), _) => {
                return Err(problem("null", &path, "This field may not be null."));
            }
            (Some(value), _) => read(value, kind, &path)?,
        };
        result.insert(name.to_owned(), value);
    }
    Ok(result)
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn read(value: &Value, kind: Kind, path: &str) -> Result<Value, ApiError> {
    let invalid = |message: &str| Err(problem("invalid", path, message));
    let whole = |minimum: i64, maximum: i64| match value.as_i64() {
        _ if !(value.is_i64() || value.is_u64()) => invalid("A valid integer is required."),
        Some(number) if number < minimum => invalid(&format!(
            "Ensure this value is greater than or equal to {minimum}."
        )),
        Some(number) if number <= maximum => Ok(value.clone()),
        _ => invalid(&format!(
            "Ensure this value is less than or equal to {maximum}."
        )),
    };
    match kind {
        Kind::Any => Ok(value.clone()),
        Kind::Bool if value.is_boolean() => Ok(value.clone()),
        Kind::Bool => invalid("Must be a valid boolean."),
        Kind::Int32 => whole(i32::MIN.into(), i32::MAX.into()),
        Kind::Int64 => whole(i64::MIN, i64::MAX),
        Kind::Percentage => match value.as_f64() {
            None => invalid("A valid number is required."),
            Some(number) if number < 0.0 => {
                invalid("Ensure this value is greater than or equal to 0.")
            }
            Some(number) if number > 100.0 => {
                invalid("Ensure this value is less than or equal to 100.")
            }
            // Some SDKs read percentages as whole numbers.
            Some(number) if number.fract() == 0.0 => Ok((number as i64).into()),
            Some(_) => Ok(value.clone()),
        },
        Kind::Text { max, blank } => match value.as_str() {
            None => invalid("Not a valid string."),
            Some("") if !blank => invalid("This field may not be blank."),
            Some(text) if text.contains('\0') => invalid("Null characters are not allowed."),
            Some(text) if text.chars().count() > max => invalid(&format!(
                "Ensure this field has no more than {max} characters."
            )),
            Some(_) => Ok(value.clone()),
        },
        Kind::Key => {
            let text = match value {
                Value::Number(number) => number.to_string().into(),
                other => other.clone(),
            };
            read(
                &text,
                Kind::Text {
                    max: usize::MAX,
                    blank: false,
                },
                path,
            )
        }
        Kind::Operator => {
            let value = match value.as_str() {
                Some("min") => "gte".into(),
                Some("max") => "lte".into(),
                _ => value.clone(),
            };
            read(&value, Kind::OneOf(OPERATORS), path)
        }
        Kind::OneOf(choices) => match value.as_str() {
            Some(text) if choices.contains(&text) => Ok(value.clone()),
            Some(text) => invalid(&format!("\"{text}\" is not a valid choice.")),
            None => invalid(&format!("\"{value}\" is not a valid choice.")),
        },
        Kind::Object(fields) => match value {
            Value::Object(value) => Ok(object(value, fields, path)?.into()),
            _ => invalid(&format!(
                "Invalid data. Expected a dictionary, but got {}.",
                type_name(value)
            )),
        },
        Kind::List { of, empty } => {
            let Value::Array(items) = value else {
                let name = type_name(value);
                return invalid(&format!(
                    "Expected a list of items but got type \"{name}\"."
                ));
            };
            if items.is_empty() && !empty {
                return invalid("This list may not be empty.");
            }
            let items = items.iter().enumerate();
            let items = items
                .map(|(index, item)| read(item, Kind::Object(of), &format!("{path}[{index}]")));
            Ok(Value::Array(items.collect::<Result<_, _>>()?))
        }
        Kind::Payloads => {
            let Value::Object(payloads) = value else {
                let name = type_name(value);
                return invalid(&format!(
                    "Expected a dictionary of items but got type \"{name}\"."
                ));
            };
            let mut texts = Map::new();
            for (key, payload) in payloads {
                let text = match payload {
                    Value::String(text) => match serde_json::from_str::<IgnoredAny>(text) {
                        Ok(_) => text.clone(),
                        Err(_) => {
                            let message = format!("Payload for key '{key}' is not valid JSON.");
                            return Err(problem("invalid_payload_json", path, message));
                        }
                    },
                    other => other.to_string(),
                };
                texts.insert(key.clone(), text.into());
            }
            Ok(texts.into())
        }
    }
}

fn list<'a>(value: &'a Map<String, Value>, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Every condition says whom it counts, and the flag does if all agree.
fn share_aggregation(filters: &mut Map<String, Value>) {
    const NAME: &str = "aggregation_group_type_index";
    let of_flag = filters.get(NAME).cloned().unwrap_or(Value::Null);
    let Some(Value::Array(conditions)) = filters.get_mut("groups") else {
        return;
    };
    let mut found = Vec::new();
    for condition in conditions {
        if let Value::Object(condition) = condition {
            found.push(
                condition
                    .entry(NAME)
                    .or_insert_with(|| of_flag.clone())
                    .clone(),
            );
        }
    }
    if let Some(first) = found.first() {
        let same = found.iter().all(|other| other == first);
        let shared = if same { first.clone() } else { Value::Null };
        filters.insert(NAME.into(), shared);
    }
}

fn variant_keys(filters: &Value) -> impl Iterator<Item = &str> {
    let variants = filters["multivariate"]["variants"].as_array();
    let keys = variants.into_iter().flatten();
    keys.filter_map(|variant| variant["key"].as_str())
}

/// Refuses names of variants that would read as another answer, in what somebody sends.
/// `stored` is what the flag has now.
pub fn check_reserved(filters: &Map<String, Value>, stored: &Value) -> Result<(), ApiError> {
    let stored: HashSet<&str> = variant_keys(stored).collect();
    let multivariate = json!({"multivariate": filters.get("multivariate")});
    let reserved = |key: &&str| {
        VARIANT_SENTINELS.contains(key)
            || (RESERVED_VARIANTS.contains(key) && !stored.contains(key))
    };
    let Some(key) = variant_keys(&multivariate).find(reserved) else {
        return Ok(());
    };
    let message = match key {
        "" => "Variant keys can't be empty. Enter a key for each variant.".to_owned(),
        _ => format!("The variant key \"{key}\" is reserved. Choose another key."),
    };
    Err(problem("reserved_variant_key", "", message))
}

fn check_variants(filters: &Map<String, Value>) -> Result<(), ApiError> {
    const PATH: &str = "multivariate.variants";
    let multivariate = filters.get("multivariate").and_then(Value::as_object);
    let variants = multivariate.map_or(&[][..], |multivariate| list(multivariate, "variants"));
    let key = |variant: &Value| variant["key"].as_str().unwrap_or_default().to_owned();
    if !variants.is_empty() {
        let sum = variants
            .iter()
            .filter_map(|variant| variant["rollout_percentage"].as_f64());
        let sum: f64 = sum.sum();
        if (sum - 100.0).abs() > 1e-9 {
            let sum = (sum * 1e10).round() / 1e10;
            let message = format!("Variant rollout percentages must sum to 100, got {sum}.");
            return Err(problem(
                "cross_field.variant_rollout_sum_not_100",
                PATH,
                message,
            ));
        }
    }
    let mut keys = HashSet::new();
    let twice: BTreeSet<_> = { variants.iter().map(key) }
        .filter(|key| !keys.insert(key.clone()))
        .collect();
    if !twice.is_empty() {
        let twice = Vec::from_iter(twice).join(", ");
        let message = format!("Variant keys must be unique, duplicated: {twice}.");
        return Err(problem(
            "cross_field.variant_keys_not_unique",
            PATH,
            message,
        ));
    }
    let payloads = filters.get("payloads").and_then(Value::as_object);
    for name in payloads.into_iter().flat_map(Map::keys) {
        let path = format!("payloads.{name}");
        if multivariate.is_some() && !keys.contains(name) {
            let message = format!("Payload key '{name}' does not match any variant key.");
            return Err(problem(
                "cross_field.payload_key_not_a_variant",
                &path,
                message,
            ));
        }
        if multivariate.is_none() && name != "true" {
            let message = format!(
                "Payload key '{name}' is invalid: boolean flags only support the 'true' key."
            );
            return Err(problem("cross_field.payload_key_not_true", &path, message));
        }
    }
    for (index, condition) in list(filters, "groups").iter().enumerate() {
        let variant = condition["variant"].as_str().unwrap_or_default();
        if !variant.is_empty() && !keys.contains(variant) {
            let message = format!("Variant override '{variant}' does not match any variant key.");
            let path = format!("groups[{index}].variant");
            return Err(problem(
                "cross_field.group_variant_not_a_variant",
                &path,
                message,
            ));
        }
    }
    Ok(())
}

/// All property filters of the conditions.
pub fn properties(filters: &Value) -> impl Iterator<Item = &Value> {
    let conditions = filters["groups"].as_array().into_iter().flatten();
    conditions.flat_map(|condition| condition["properties"].as_array().into_iter().flatten())
}

fn pattern(property: &Value) -> Option<&str> {
    let operator = property["operator"].as_str()?;
    matches!(operator, "regex" | "not_regex").then(|| property["value"].as_str())?
}

/// The texts of all regex filters.
pub fn patterns(filters: &Value) -> HashSet<&str> {
    properties(filters).filter_map(pattern).collect()
}

fn check_conditions(filters: &Map<String, Value>, known: &HashSet<&str>) -> Result<(), ApiError> {
    let conditions = list(filters, "groups").iter().enumerate();
    let conditions = conditions.filter_map(|(index, condition)| {
        Some((format!("groups[{index}]"), condition.as_object()?))
    });
    let located: Vec<_> = conditions
        .flat_map(|(path, condition)| {
            let aggregation = &condition["aggregation_group_type_index"];
            let properties = list(condition, "properties").iter().enumerate();
            properties.map(move |(index, property)| {
                (format!("{path}.properties[{index}]"), aggregation, property)
            })
        })
        .collect();
    for (path, aggregation, property) in &located {
        let kind = property["type"].as_str().unwrap_or_default();
        if aggregation.is_null() && kind == "group" {
            let message =
                "Person-aggregated conditions can only use person, cohort, and flag properties.";
            return Err(problem(
                "cross_field.person_aggregation_property_type",
                path,
                message,
            ));
        }
        if !aggregation.is_null() && kind != "group" {
            let message = "Group-aggregated conditions can only use group properties.";
            return Err(problem(
                "cross_field.group_aggregation_property_type",
                path,
                message,
            ));
        }
        if !aggregation.is_null() && property["group_type_index"] != **aggregation {
            let message = "Group properties must match the condition set's group type.";
            return Err(problem(
                "cross_field.group_property_type_index_mismatch",
                path,
                message,
            ));
        }
    }
    for (path, _, property) in &located {
        check_operator(path, property)?;
    }
    let mut left = MAX_PATTERNS;
    for (path, _, property) in &located {
        let Some(pattern) = pattern(property).filter(|pattern| !known.contains(pattern)) else {
            continue;
        };
        let path = format!("{path}.value");
        match matching::pattern_size(pattern, left) {
            Ok(size) => left -= size,
            Err(PatternError::Invalid | PatternError::TooLarge) => {
                return Err(problem("invalid_input", &path, "invalid regex pattern"));
            }
            Err(PatternError::NotAllowed) => {
                let message = "The regex patterns need too much memory. Use a shorter pattern or \
                               a smaller number of repetitions.";
                return Err(problem("invalid_input", &path, message));
            }
        }
    }
    Ok(())
}

fn check_operator(path: &str, property: &Value) -> Result<(), ApiError> {
    use Operator::*;
    let name = property["operator"].as_str();
    let operator = serde_json::from_value::<Option<Operator>>(property["operator"].clone());
    let operator = operator.unwrap_or_default();
    let kind = property["type"].as_str().unwrap_or_default();
    let is_membership = matches!(operator, Some(In | NotIn));
    let at_operator = format!("{path}.operator");
    if kind == "flag" && operator != Some(FlagEvaluatesTo) {
        let message = "Flag properties must use the 'flag_evaluates_to' operator.";
        let code = "cross_field.flag_property_requires_flag_evaluates_to";
        return Err(problem(code, &at_operator, message));
    }
    // Without an operator, the matcher reads a cohort filter as `in`.
    let (Some(operator), Some(name)) = (operator, name) else {
        return Ok(());
    };
    if is_membership && kind != "cohort" {
        let message = format!("Operator {name} is only supported on cohort properties.");
        return Err(problem(
            "cross_field.in_not_in_requires_cohort",
            &at_operator,
            message,
        ));
    }
    if kind == "cohort" && !is_membership {
        let message =
            format!("Cohort properties must use the 'in' or 'not_in' operator, not '{name}'.");
        return Err(problem(
            "cross_field.cohort_requires_in_or_not_in",
            &at_operator,
            message,
        ));
    }

    let value = &property["value"];
    let shown = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    let (code, message) = match operator {
        IsDateExact | IsDateAfter | IsDateBefore if !dates::is_valid_filter(value) => (
            "cross_field.date_value_not_parseable",
            format!("Invalid date value: {shown}."),
        ),
        Regex | NotRegex | Icontains | NotIcontains | StartsWith | NotStartsWith | EndsWith
        | NotEndsWith
            if !value.is_string() =>
        {
            let message = format!("Operator {name} requires a string value.");
            ("cross_field.operator_requires_string_value", message)
        }
        Gt | Gte | Lt | Lte if !(value.is_string() || value.is_number()) => {
            let message = format!("Operator {name} requires a string or number value.");
            ("cross_field.operator_requires_string_value", message)
        }
        IcontainsMulti | NotIcontainsMulti if !value.is_array() => {
            let message = format!("Operator {name} requires a list of values.");
            ("cross_field.operator_requires_list_value", message)
        }
        SemverGt | SemverGte | SemverLt | SemverLte | SemverEq | SemverNeq | SemverTilde
        | SemverCaret | SemverWildcard => match value.as_str() {
            Some(text) if matching::is_valid_version(text, operator) => return Ok(()),
            Some(text) => {
                let message = format!("Invalid semver value for operator {name}: {text}.");
                ("cross_field.semver_value_invalid", message)
            }
            None => {
                let message =
                    format!("Invalid value for operator {name}: expected a semver string.");
                ("cross_field.semver_value_invalid", message)
            }
        },
        _ => return Ok(()),
    };
    Err(problem(code, &format!("{path}.value"), message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(filters: Value) -> Result<Value, String> {
        let filters = filters.as_object().unwrap();
        check(filters, None).map_err(|error| error.to_string())
    }

    fn with_property(property: Value) -> Result<Value, String> {
        run(json!({"groups": [{"properties": [property]}]}))
    }

    #[test]
    fn keeps_known_keys_in_one_form() {
        let result = run(json!({
            "groups": [
                {"properties": null, "rollout_percentage": 50.0, "unknown": 1},
                {"properties": [{"key": 7, "type": "person", "operator": "min", "value": 3,
                                 "cohort_deleted": true}]},
            ],
            "payloads": {"true": {"a": 1}},
            "holdout_groups": null,
            "super_groups": [],
        }));
        let expected = json!({
            "groups": [
                {"properties": [], "rollout_percentage": 50, "aggregation_group_type_index": null},
                {"properties": [{"key": "7", "type": "person", "operator": "gte", "value": 3}],
                 "aggregation_group_type_index": null},
            ],
            "payloads": {"true": "{\"a\":1}"},
            "aggregation_group_type_index": null,
        });
        assert_eq!(result.unwrap(), expected);
        assert_eq!(run(json!({})).unwrap(), json!({"groups": []}));
    }

    #[test]
    fn aggregation_is_shared() {
        let result = run(json!({
            "aggregation_group_type_index": 1,
            "groups": [{}, {"aggregation_group_type_index": null}],
        }));
        let result = result.unwrap();
        assert_eq!(result["aggregation_group_type_index"], Value::Null);
        assert_eq!(result["groups"][0]["aggregation_group_type_index"], 1);
    }

    #[test]
    fn refuses_what_the_evaluator_cannot_read() {
        let variants = |variants: Value| json!({"multivariate": {"variants": variants}});
        let property = |key: Value, kind: &str, operator: &str, value: Value| {
            let property = json!({"key": key, "type": kind, "operator": operator, "value": value});
            json!({"groups": [{"properties": [property]}]})
        };
        let deep = (0..200).fold(json!(1), |inner, _| json!([inner]));
        let cases = [
            (
                json!({"version": 2}),
                "filters.version is reserved. Remove it from the request.",
            ),
            (
                json!({"groups": {}}),
                "groups: Expected a list of items but got type \"dict\".",
            ),
            (
                json!({"groups": null}),
                "groups: This field may not be null.",
            ),
            (
                json!({"groups": [1]}),
                "groups[0]: Invalid data. Expected a dictionary, but got int.",
            ),
            (
                json!({"groups": [{"rollout_percentage": "5"}]}),
                "groups[0].rollout_percentage: A valid number is required.",
            ),
            (
                json!({"groups": [{"rollout_percentage": 101}]}),
                "groups[0].rollout_percentage: Ensure this value is less than or equal to 100.",
            ),
            (
                json!({"groups": [{"rollout_percentage": -0.1}]}),
                "groups[0].rollout_percentage: Ensure this value is greater than or equal to 0.",
            ),
            (
                json!({"aggregation_group_type_index": 1.0}),
                "aggregation_group_type_index: A valid integer is required.",
            ),
            (
                json!({"aggregation_group_type_index": 2_147_483_648_i64}),
                "aggregation_group_type_index: Ensure this value is less than or equal to 2147483647.",
            ),
            (
                json!({"early_exit": "true"}),
                "early_exit: Must be a valid boolean.",
            ),
            (
                json!({"holdout": {"id": 1}}),
                "holdout.exclusion_percentage: This field is required.",
            ),
            (
                json!({"groups": [{"sort_key": deep}]}),
                "Feature flag filters are nested too deeply.",
            ),
            (
                variants(json!([])),
                "multivariate.variants: This list may not be empty.",
            ),
            (
                variants(json!([{"key": "a", "rollout_percentage": 99.05}])),
                "multivariate.variants: Variant rollout percentages must sum to 100, got 99.05.",
            ),
            (
                variants(
                    json!([{"key": "a", "rollout_percentage": 50}, {"key": "a", "rollout_percentage": 50}]),
                ),
                "multivariate.variants: Variant keys must be unique, duplicated: a.",
            ),
            (
                json!({"payloads": {"a": 1}}),
                "payloads.a: Payload key 'a' is invalid: boolean flags only support the 'true' key.",
            ),
            (
                json!({"payloads": {"true": "{"}}),
                "payloads: Payload for key 'true' is not valid JSON.",
            ),
            (
                json!({"groups": [{"variant": "x"}]}),
                "groups[0].variant: Variant override 'x' does not match any variant key.",
            ),
            (
                property(json!("a"), "event", "exact", json!(1)),
                "groups[0].properties[0].type: \"event\" is not a valid choice.",
            ),
            (
                property(json!("a"), "person", "between", json!([1, 2])),
                "groups[0].properties[0].operator: \"between\" is not a valid choice.",
            ),
            (
                property(json!("a"), "group", "exact", json!(1)),
                "groups[0].properties[0]: Person-aggregated conditions can only use person, cohort, and flag properties.",
            ),
            (
                property(json!("1"), "flag", "exact", json!(true)),
                "groups[0].properties[0].operator: Flag properties must use the 'flag_evaluates_to' operator.",
            ),
            (
                property(json!("id"), "cohort", "exact", json!(1)),
                "groups[0].properties[0].operator: Cohort properties must use the 'in' or 'not_in' operator, not 'exact'.",
            ),
            (
                property(json!("a"), "person", "in", json!([1])),
                "groups[0].properties[0].operator: Operator in is only supported on cohort properties.",
            ),
            (
                property(json!("a"), "person", "is_date_after", json!("soon")),
                "groups[0].properties[0].value: Invalid date value: soon.",
            ),
            (
                property(json!("a"), "person", "icontains", json!(1)),
                "groups[0].properties[0].value: Operator icontains requires a string value.",
            ),
            (
                property(json!("a"), "person", "gt", json!([1])),
                "groups[0].properties[0].value: Operator gt requires a string or number value.",
            ),
            (
                property(json!("a"), "person", "icontains_multi", json!("x")),
                "groups[0].properties[0].value: Operator icontains_multi requires a list of values.",
            ),
            (
                property(json!("a"), "person", "semver_gt", json!("1.x")),
                "groups[0].properties[0].value: Invalid semver value for operator semver_gt: 1.x.",
            ),
            (
                property(json!("a"), "person", "regex", json!("(")),
                "groups[0].properties[0].value: invalid regex pattern",
            ),
        ];
        for (filters, expected) in cases {
            assert_eq!(run(filters.clone()).unwrap_err(), expected, "{filters}");
        }
    }

    #[test]
    fn accepts_what_the_evaluator_reads() {
        for property in [
            json!({"key": "id", "type": "cohort", "value": 1}),
            json!({"key": "id", "type": "cohort", "value": 1, "operator": "not_in"}),
            json!({"key": "a", "type": "person", "value": "-7d", "operator": "is_date_before"}),
            json!({"key": "a", "type": "person", "value": "1.2.*", "operator": "semver_wildcard"}),
            json!({"key": "a", "type": "person", "value": "(?=x)", "operator": "regex"}),
            json!({"key": "a", "type": "person", "operator": "is_set"}),
            json!({"key": 5, "type": "flag", "value": true, "operator": "flag_evaluates_to"}),
        ] {
            let filters = with_property(property.clone())
                .unwrap_or_else(|error| panic!("{property}: {error}"));
            assert!(model::read_filters(&filters).is_some(), "{property}");
        }
    }

    #[test]
    fn reserved_variant_names() {
        let with = |key: &str| json!({"multivariate": {"variants": [{"key": key}]}});
        let refused = |key: &str, stored: Value| {
            let result = check_reserved(with(key).as_object().unwrap(), &stored);
            result.err().map(|error| error.to_string())
        };
        for key in ["true", "false", "null", "$true", "$false"] {
            let expected = format!("The variant key \"{key}\" is reserved. Choose another key.");
            assert_eq!(refused(key, json!({})), Some(expected.clone()));
            let kept = !key.starts_with('$');
            assert_eq!(refused(key, with(key)).is_none(), kept, "{key}");
            assert_eq!(refused(key, with("other")), Some(expected));
        }
        let empty = "Variant keys can't be empty. Enter a key for each variant.";
        assert_eq!(refused("", Value::Null).as_deref(), Some(empty));
        assert_eq!(refused("", with("")), None);
        for key in ["True", "NULL", "on", "0"] {
            assert_eq!(refused(key, json!({})), None);
        }
    }

    /// Together they would take seconds and much memory to compile.
    #[test]
    fn large_patterns() {
        let filters = |pattern: &str, count: usize| {
            let property = |index| {
                let value = format!("{pattern}{index}");
                json!({"key": "a", "type": "person", "value": value, "operator": "regex"})
            };
            let properties: Vec<Value> = (0..count).map(property).collect();
            json!({"groups": [{"properties": properties}]})
        };
        assert!(run(filters("^[a-z0-9.]+@example\\.(com|org)$", 200)).is_ok());
        // A usual pattern for addresses, with letters of all languages.
        assert!(run(filters("^[\\w.-]{1,64}@[\\w-]+\\.com$", 2)).is_ok());
        for (large, reason) in [
            (filters("\\w{20}", 50), "too much memory"),
            // As in PostHog.
            (filters("\\w{250}", 1), "invalid regex pattern"),
        ] {
            let error = run(large.clone()).unwrap_err();
            assert!(error.contains(reason), "{error}");
            // A flag that has them can still be changed otherwise.
            assert!(check(large.as_object().unwrap(), Some(&large)).is_ok());
        }
    }

    #[test]
    fn a_stored_pattern_is_not_refused() {
        let filters = json!({"groups": [{"properties": [
            {"key": "a", "type": "person", "value": "(", "operator": "regex"}]}]});
        assert!(check(filters.as_object().unwrap(), Some(&filters)).is_ok());
    }
}
