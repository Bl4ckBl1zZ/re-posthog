//! Feature flags: `posthog_featureflag.filters`, and the column `rollout_percentage`
//! from before it.
//!
//! A flag must give the answer that PostHog's server gives today for the stored row.
//! The server reads `filters` as it is stored (`FeatureFlag.get_filters`), with the types
//! in `rust/feature-flags/src/flags/flag_models.rs` and `property_models.rs`. So:
//! - What the server reads stays, also where the owner surely meant something else.
//! - What it ignores is left out, with a note about what it held.
//! - What it cannot read is `KeptOnly`: the server leaves such a flag out of every
//!   answer (`LenientFlags`), which is not the same as false.

use std::fmt;

use serde_json::{Map, Value, json};

use super::fields::{free_key, is_blank, join};
use super::nodes::quoted;
use super::{Conversion, Notes, deep_failure, too_deep};
use crate::check::Ctx;
use crate::source::SourceError;

/// The columns of `posthog_featureflag` that decide how a flag evaluates.
#[derive(Clone, Copy)]
pub struct FlagRow<'a> {
    pub filters: &'a Value,
    /// The column, not the field in `filters`. PostHog does not read it any more.
    pub rollout_percentage: Option<f64>,
    /// The payloads are then encrypted text and not JSON.
    pub has_encrypted_payloads: bool,
    pub old: OldForms,
}

/// Old forms that the version of the source still reads. An update of PostHog rewrites
/// them once, in the migrations `1051_backfill_holdout_format` and
/// `1078_backfill_feature_enrollment_fix`. After that nothing reads them, so one that is
/// still there has no effect. The default is a source with these migrations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OldForms {
    pub holdout_groups: bool,
    pub super_groups: bool,
}

impl OldForms {
    pub async fn read(ctx: &Ctx<'_>) -> Result<Self, SourceError> {
        const TABLE: &str = "django_migrations";
        if !ctx.has_table(TABLE) {
            return Ok(Self::default());
        }
        let sql = "SELECT name::text FROM django_migrations WHERE app = 'posthog'";
        let names: Vec<(String,)> = ctx.pg(TABLE, sql).all().await?;
        Ok(Self::of(names.iter().map(|(name,)| name.as_str())))
    }

    /// From the names of the migrations of the app `posthog` that the source has run.
    pub fn of<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let (mut any, mut holdout, mut enrollment) = (false, false, false);
        for name in names {
            any = true;
            // One that stands for all before it.
            let squash = name.starts_with("0001_squash");
            holdout |= squash || name.starts_with("1051_backfill_holdout");
            enrollment |= squash || name == "1078_backfill_feature_enrollment_fix";
        }
        Self {
            holdout_groups: any && !holdout,
            super_groups: any && !enrollment,
        }
    }
}

/// Without `filters`, which can hold customer data.
impl fmt::Debug for FlagRow<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlagRow")
            .field("rollout_percentage", &self.rollout_percentage)
            .field("has_encrypted_payloads", &self.has_encrypted_payloads)
            .field("old", &self.old)
            .finish_non_exhaustive()
    }
}

/// `OperatorType`. It has more than the API of PostHog accepts for a flag.
pub const OPERATORS: &[&str] = &[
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
    "min",
    "lt",
    "lte",
    "max",
    "between",
    "not_between",
    "is_set",
    "is_not_set",
    "is_date_exact",
    "is_date_after",
    "is_date_before",
    "in",
    "not_in",
    "flag_evaluates_to",
    "semver_eq",
    "semver_neq",
    "semver_gt",
    "semver_gte",
    "semver_lt",
    "semver_lte",
    "semver_tilde",
    "semver_caret",
    "semver_wildcard",
];

const FILTER_KEYS: &[&str] = &[
    "groups",
    "multivariate",
    "aggregation_group_type_index",
    "payloads",
    "feature_enrollment",
    "holdout",
    "early_exit",
    "version",
];
const GROUP_KEYS: &[&str] = &[
    "properties",
    "rollout_percentage",
    "variant",
    "aggregation_group_type_index",
    "description",
    "sort_key",
    "exposure_frozen",
    "exposure_frozen_cohort",
];
const PROPERTY_KEYS: &[&str] = &[
    "key",
    "value",
    "type",
    "operator",
    "group_type_index",
    "label",
    "cohort_name",
    "cohort_deleted",
    "cohort_missing",
    "group_key_names",
];
const VARIANT_KEYS: &[&str] = &["key", "name", "rollout_percentage", "description"];

/// Gives the current `filters` of a flag.
pub fn convert_flag(row: FlagRow) -> Conversion {
    if too_deep(row.filters) {
        return deep_failure();
    }
    let mut notes = Notes::default();
    let original = || row.filters.clone();
    let Value::Object(stored) = row.filters else {
        notes.fail(
            "",
            "not an object; PostHog leaves this flag out of every answer",
        );
        return notes.finish(Value::Null, original);
    };
    // `config_format.rs`: any other version is another format.
    if let Some(version) = stored.get("version")
        && version.as_f64() != Some(1.0)
    {
        let message = "a newer flag format, with rules in place of groups";
        notes.block("version", message);
        return notes.finish(original(), original);
    }
    readable(stored, &mut notes);
    if notes.blocked {
        return notes.finish(original(), original);
    }

    let mut filters = stored.clone();
    old_forms(&mut filters, row.old, &mut notes);
    ignored(&mut filters, row.rollout_percentage, &mut notes);
    if let Some(Value::Array(groups)) = filters.get_mut("groups") {
        for (i, group) in groups.iter_mut().enumerate() {
            if let Value::Object(group) = group {
                condition(group, &format!("groups[{i}]"), &mut notes);
            }
        }
    }
    variants(&mut filters, &mut notes);
    share(
        at(&filters, "holdout"),
        "exclusion_percentage",
        "holdout",
        &mut notes,
    );
    if !row.has_encrypted_payloads {
        payloads(at(&filters, "payloads"), &mut notes);
    }
    unknown(&filters, FILTER_KEYS, "", &mut notes);
    notes.finish(filters.into(), original)
}

/// Null if there is no such key.
fn at<'a>(map: &'a Map<String, Value>, key: &str) -> &'a Value {
    map.get(key).unwrap_or(&Value::Null)
}

/// The JSON types that the server insists on.
#[derive(Clone, Copy)]
enum Type {
    Bool,
    Int32,
    Int64,
    Number,
    Text,
    TextOrNumber,
    Operator,
    Kind,
}

impl Type {
    fn fits(self, value: &Value) -> bool {
        let one_of = |words: &[&str]| value.as_str().is_some_and(|v| words.contains(&v));
        match self {
            Self::Bool => value.is_boolean(),
            Self::Int32 => value.as_i64().is_some_and(|n| i32::try_from(n).is_ok()),
            Self::Int64 => value.is_i64(),
            Self::Number => value.is_number(),
            Self::Text => value.is_string(),
            Self::TextOrNumber => value.is_string() || value.is_number(),
            Self::Operator => one_of(OPERATORS),
            Self::Kind => one_of(&["person", "person_metadata", "cohort", "group", "flag"]),
        }
    }
}

const UNREADABLE: &str = "PostHog cannot read this, and leaves the flag out of every answer";

/// Blocks if the server cannot read the document.
fn readable(filters: &Map<String, Value>, notes: &mut Notes) {
    let int = "aggregation_group_type_index";
    let optional = [
        (int, Type::Int32),
        ("feature_enrollment", Type::Bool),
        ("early_exit", Type::Bool),
    ];
    fields(filters, &[], &optional, "", notes);
    // Missing is an empty list, null is not.
    for (group, path) in objects(filters.get("groups"), "groups", notes) {
        let optional = [
            ("rollout_percentage", Type::Number),
            ("variant", Type::Text),
            (int, Type::Int32),
        ];
        fields(group, &[], &optional, &path, notes);
        let properties = group.get("properties").filter(|p| !p.is_null());
        for (property, path) in objects(properties, &join(&path, "properties"), notes) {
            let required = [("key", Type::TextOrNumber), ("type", Type::Kind)];
            let optional = [
                ("operator", Type::Operator),
                ("negation", Type::Bool),
                ("group_type_index", Type::Int32),
            ];
            fields(property, &required, &optional, &path, notes);
        }
    }
    match filters.get("multivariate") {
        None | Some(Value::Null) => {}
        Some(Value::Object(multivariate)) => {
            let path = "multivariate.variants";
            if !multivariate.contains_key("variants") {
                notes.block(path, UNREADABLE);
            }
            for (variant, path) in objects(multivariate.get("variants"), path, notes) {
                let required = [("key", Type::Text), ("rollout_percentage", Type::Number)];
                fields(variant, &required, &[("name", Type::Text)], &path, notes);
            }
        }
        Some(_) => notes.block("multivariate", UNREADABLE),
    }
    match filters.get("holdout") {
        None | Some(Value::Null) => {}
        Some(Value::Object(holdout)) => {
            let required = [("id", Type::Int64), ("exclusion_percentage", Type::Number)];
            fields(holdout, &required, &[], "holdout", notes);
        }
        Some(_) => notes.block("holdout", UNREADABLE),
    }
}

/// The objects of a list with their paths.
fn objects<'a>(
    list: Option<&'a Value>,
    path: &str,
    notes: &mut Notes,
) -> Vec<(&'a Map<String, Value>, String)> {
    let items = match list {
        None => return Vec::new(),
        Some(Value::Array(items)) => items,
        Some(_) => {
            notes.block(path, UNREADABLE);
            return Vec::new();
        }
    };
    let mut result = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let path = format!("{path}[{i}]");
        match item {
            Value::Object(map) => result.push((map, path)),
            _ => notes.block(&path, UNREADABLE),
        }
    }
    result
}

fn fields(
    map: &Map<String, Value>,
    required: &[(&str, Type)],
    optional: &[(&str, Type)],
    path: &str,
    notes: &mut Notes,
) {
    for (key, wanted) in required {
        if !map.get(*key).is_some_and(|v| wanted.fits(v)) {
            notes.block(&join(path, key), UNREADABLE);
        }
    }
    for (key, wanted) in optional {
        if map
            .get(*key)
            .is_some_and(|v| !v.is_null() && !wanted.fits(v))
        {
            notes.block(&join(path, key), UNREADABLE);
        }
    }
}

/// What an update of PostHog does with the old forms that the source still reads.
fn old_forms(filters: &mut Map<String, Value>, old: OldForms, notes: &mut Notes) {
    let is_list = |value: Option<&Value>| {
        value
            .and_then(Value::as_array)
            .is_some_and(|list| !list.is_empty())
    };
    if old.super_groups && is_list(filters.get("super_groups")) {
        filters.remove("super_groups");
        if filters.insert("feature_enrollment".into(), true.into()) != Some(true.into()) {
            let message = "the old early access condition, now `feature_enrollment`";
            notes.changed("super_groups", message);
        }
    }
    let has_holdout = filters.get("holdout").is_some_and(|h| !is_blank(h));
    if old.holdout_groups && !has_holdout && is_list(filters.get("holdout_groups")) {
        let first = &filters["holdout_groups"][0];
        let id = first["variant"]
            .as_str()
            .and_then(|variant| variant.split_once('-'))
            .and_then(|(_, id)| id.trim().parse::<i64>().ok());
        let share = match &first["rollout_percentage"] {
            Value::Null => Some(json!(100)),
            share => share.is_number().then(|| share.clone()),
        };
        if let (Some(id), Some(share)) = (id, share) {
            filters.remove("holdout_groups");
            let holdout = json!({"id": id, "exclusion_percentage": share});
            filters.insert("holdout".into(), holdout);
            notes.changed("holdout_groups", "the old form of a holdout, now `holdout`");
        }
    }
}

/// Old forms that PostHog's server does not look at any more.
fn ignored(filters: &mut Map<String, Value>, column: Option<f64>, notes: &mut Notes) {
    let has_conditions = filters.get("groups").is_some_and(|g| !is_blank(g));
    // Both come before the conditions in `get_match`.
    let has_other = filters.get("feature_enrollment") == Some(&true.into())
        || filters.get("holdout").is_some_and(Value::is_object);
    let effect = if has_conditions || has_other {
        "PostHog does not read it, so it is left out"
    } else {
        "PostHog does not read it, so the flag is off, there and here. Add a condition to \
         switch it on"
    };
    if let Some(percentage) = column {
        let message = format!("the old column held {percentage} %. {effect}");
        notes.lossy("rollout_percentage", message);
    }
    if let Some(old) = filters
        .remove("rollout_percentage")
        .filter(|p| !p.is_null())
    {
        let held = old
            .as_f64()
            .map_or("something else than a number".into(), |p| format!("{p} %"));
        notes.lossy(
            "rollout_percentage",
            format!("the old field held {held}. {effect}"),
        );
    }
    if let Some(old) = filters.remove("properties").filter(|p| !is_blank(p)) {
        let count = match &old {
            Value::Array(items) => items.len(),
            Value::Object(map) => map.len(),
            _ => 1,
        };
        let message = format!("the old field held {count} property filters. {effect}");
        notes.lossy("properties", message);
    }
    if filters
        .remove("super_groups")
        .is_some_and(|s| !is_blank(&s))
    {
        let message = "the old early access condition. PostHog reads only `feature_enrollment`, \
                       so it is left out";
        notes.lossy("super_groups", message);
    }
    if filters
        .remove("holdout_groups")
        .is_some_and(|h| !is_blank(&h))
    {
        let message = "the old form of a holdout. PostHog reads only `holdout`, so it is left out";
        notes.lossy("holdout_groups", message);
    }
    if !filters.contains_key("groups") {
        filters.insert("groups".into(), json!([]));
    }
    if !has_conditions {
        let message = if has_other {
            "a flag without conditions, so only early access or a holdout can switch it on"
        } else {
            "a flag without conditions is off for everyone"
        };
        notes.unused("groups", message);
    }
}

fn condition(group: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    if group.get("properties").is_none_or(Value::is_null) {
        group.insert("properties".into(), json!([]));
    }
    if let Some(Value::Array(properties)) = group.get_mut("properties") {
        for (i, property) in properties.iter_mut().enumerate() {
            if let Value::Object(map) = property {
                clean(map, &format!("{path}.properties[{i}]"), notes);
            }
        }
    }
    let share_path = join(path, "rollout_percentage");
    out_of_range(at(group, "rollout_percentage"), &share_path, notes);
    unknown(group, GROUP_KEYS, path, notes);
}

fn clean(map: &mut Map<String, Value>, path: &str, notes: &mut Notes) {
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (kind, operator) = (text("type"), text("operator"));
    // `serde(alias)` in `OperatorType`
    if let Some(name) = match operator.as_str() {
        "min" => Some("gte"),
        "max" => Some("lte"),
        _ => None,
    } {
        map.insert("operator".into(), name.into());
        notes.changed(
            &join(path, "operator"),
            format!("another name for `{name}`"),
        );
    }
    // `deserialize_key`
    if let Some(number) = map.get("key").filter(|k| k.is_number()) {
        let key = number.to_string();
        map.insert("key".into(), key.into());
        notes.changed(&join(path, "key"), "stored as another type, now text");
    }
    // `is_condition_match` never looks at it. It counts only inside a cohort.
    match map.remove("negation") {
        Some(Value::Bool(true)) => {
            let message = "PostHog ignores it in a flag, so the condition is not reversed";
            notes.lossy(&join(path, "negation"), message);
        }
        Some(Value::Bool(false)) => notes.changed(&join(path, "negation"), "left out, no effect"),
        _ => {}
    }
    // `match_property`, `cohort_operator_is_supported`, `match_flag_value_to_flag_filter`
    let never = match kind.as_str() {
        "cohort" => !["", "in", "not_in"].contains(&operator.as_str()),
        "flag" => operator != "flag_evaluates_to",
        _ => ["in", "not_in", "flag_evaluates_to"].contains(&operator.as_str()),
    };
    if never {
        let message = format!(
            "{} never matches on type `{kind}`, as in PostHog",
            quoted(&operator)
        );
        notes.unused(&join(path, "operator"), message);
    }
    if kind == "cohort" {
        // `get_cohort_id`
        let path = join(path, "value");
        match map.get("value") {
            Some(Value::String(text)) if text.parse::<i32>().is_ok() => {
                let id: i32 = text.parse().unwrap_or_default();
                map.insert("value".into(), id.into());
                notes.changed(&path, "cohort id, now a number");
            }
            Some(value) if Type::Int32.fits(value) => {}
            _ => notes.unused(
                &path,
                "not the id of a cohort, so the flag fails, as in PostHog",
            ),
        }
    }
    unknown(map, PROPERTY_KEYS, path, notes);
}

/// Percentages stay as they are. Limiting them would change a flag: an empty
/// `distinct_id` has the hash 0, which passes 0 % but not less.
fn out_of_range(percentage: &Value, path: &str, notes: &mut Notes) {
    if percentage
        .as_f64()
        .is_some_and(|p| !(0.0..=100.0).contains(&p))
    {
        notes.unused(path, "not between 0 and 100, kept as PostHog reads it");
    }
}

fn share(of: &Value, key: &str, path: &str, notes: &mut Notes) {
    out_of_range(&of[key], &join(path, key), notes);
}

fn variants(filters: &mut Map<String, Value>, notes: &mut Notes) {
    let Some(Value::Object(multivariate)) = filters.get("multivariate") else {
        return;
    };
    unknown(multivariate, &["variants"], "multivariate", notes);
    let path = "multivariate.variants";
    let variants = at(multivariate, "variants")
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    for (i, variant) in variants.iter().enumerate() {
        let path = format!("{path}[{i}]");
        share(variant, "rollout_percentage", &path, notes);
        if let Value::Object(variant) = variant {
            unknown(variant, VARIANT_KEYS, &path, notes);
        }
    }
    if variants.is_empty() {
        filters.insert("multivariate".into(), Value::Null);
        notes.changed(path, "no variants, so not a multivariate flag");
    }
}

/// Payloads are sent to clients as they are stored, also when they are not text.
fn payloads(payloads: &Value, notes: &mut Notes) {
    let payloads = match payloads {
        Value::Null => return,
        Value::Object(map) => map,
        _ => return notes.unused("payloads", "not an object, so there is no payload"),
    };
    for (i, payload) in payloads.values().enumerate() {
        let path = format!("payloads[key {i}]");
        match payload {
            Value::String(text) => {
                if serde_json::from_str::<serde::de::IgnoredAny>(text).is_err() {
                    notes.unused(&path, "not valid JSON, sent to clients as it is");
                }
            }
            _ => notes.unused(&path, "not JSON as text, sent to clients as it is"),
        }
    }
}

fn unknown(map: &Map<String, Value>, known: &[&str], path: &str, notes: &mut Notes) {
    for key in map.keys().filter(|k| !known.contains(&k.as_str())) {
        notes.unused(
            &free_key(path, map.keys(), key),
            "unknown key, kept and not used",
        );
    }
}
