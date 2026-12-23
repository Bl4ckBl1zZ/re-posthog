//! A converted flag gives the answer that PostHog's server gives today for the stored row.
//!
//! The types here are those the server reads a flag with (`flag_models.rs`,
//! `property_models.rs`), so two documents that read the same get the same answers.

use std::collections::HashMap;
use std::fs;

use app_migrate::convert::{
    CohortRow, Conversion, FlagRow, NoteKind, OldForms, Outcome, convert_cohort, convert_flag,
};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use crate::paths;

#[derive(Debug, PartialEq, Deserialize)]
struct Filters {
    #[serde(default)]
    groups: Vec<Group>,
    multivariate: Option<Multivariate>,
    aggregation_group_type_index: Option<i32>,
    payloads: Option<Value>,
    feature_enrollment: Option<bool>,
    holdout: Option<Holdout>,
    early_exit: Option<bool>,
    #[serde(flatten)]
    rest: Rest,
}

/// `extra` in the server's types, for keys it does not know. It also matters for known
/// ones: with `flatten`, serde does not read a list in place of an object.
#[derive(Debug, Default)]
struct Rest;

impl PartialEq for Rest {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<'de> Deserialize<'de> for Rest {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        HashMap::<String, IgnoredAny>::deserialize(from).map(|_| Self)
    }
}

#[derive(Debug, PartialEq, Deserialize)]
struct Group {
    properties: Option<Vec<Property>>,
    rollout_percentage: Option<f64>,
    variant: Option<String>,
    // Missing and null differ.
    #[serde(default, deserialize_with = "present")]
    aggregation_group_type_index: Option<Option<i32>>,
    #[serde(flatten)]
    rest: Rest,
}

fn present<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Option<i32>>, D::Error> {
    Option::deserialize(from).map(Some)
}

#[derive(Debug, PartialEq, Deserialize)]
struct Property {
    #[serde(deserialize_with = "text_or_number")]
    key: String,
    value: Option<Value>,
    operator: Option<Operator>,
    #[serde(rename = "type")]
    kind: Kind,
    negation: Option<bool>,
    group_type_index: Option<i32>,
    #[serde(flatten)]
    rest: Rest,
}

fn text_or_number<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    match Value::deserialize(from)? {
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(serde::de::Error::custom("neither text nor a number")),
    }
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Person,
    PersonMetadata,
    Cohort,
    Group,
    Flag,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operator {
    Exact,
    IsNot,
    Icontains,
    NotIcontains,
    IcontainsMulti,
    NotIcontainsMulti,
    StartsWith,
    NotStartsWith,
    EndsWith,
    NotEndsWith,
    Regex,
    NotRegex,
    Gt,
    Lt,
    #[serde(alias = "min")]
    Gte,
    #[serde(alias = "max")]
    Lte,
    Between,
    NotBetween,
    SemverGt,
    SemverGte,
    SemverLt,
    SemverLte,
    SemverEq,
    SemverNeq,
    SemverTilde,
    SemverCaret,
    SemverWildcard,
    IsSet,
    IsNotSet,
    IsDateExact,
    IsDateAfter,
    IsDateBefore,
    In,
    NotIn,
    FlagEvaluatesTo,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Multivariate {
    variants: Vec<Variant>,
    #[serde(flatten)]
    rest: Rest,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Variant {
    key: String,
    name: Option<String>,
    rollout_percentage: f64,
    #[serde(flatten)]
    rest: Rest,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Holdout {
    id: i64,
    exclusion_percentage: f64,
    #[serde(flatten)]
    rest: Rest,
}

/// What the server knows of a stored document. `None` if it cannot read it.
fn read(stored: &Value) -> Option<Filters> {
    let version = stored.as_object()?.get("version");
    if version.is_some_and(|v| v.as_f64() != Some(1.0)) {
        return None;
    }
    // The server reads text once, and so did whoever made `stored`. Reading it a second
    // time can move a decimal: `serde_json` reads 31.025751740752998 as 31.025751740753.
    let mut filters = Filters::deserialize(stored).ok()?;
    // Differences that the server makes nothing of.
    filters.multivariate = filters.multivariate.filter(|m| !m.variants.is_empty());
    for group in &mut filters.groups {
        let properties = group.properties.get_or_insert_default();
        for property in properties {
            property.negation = None;
            if property.kind == Kind::Cohort {
                let id = property.value.as_ref().and_then(cohort_id);
                property.value = id.map(Value::from).or(property.value.take());
            }
        }
    }
    Some(filters)
}

fn cohort_id(value: &Value) -> Option<i32> {
    match value {
        Value::Number(number) => number.as_i64()?.try_into().ok(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// The rule for every flag: readable for the server means `Ready` with the same content,
/// anything else is not calculated here either.
#[track_caller]
pub fn same_for_the_server(stored: &Value, converted: &Conversion) {
    match read(stored) {
        Some(filters) => {
            assert_eq!(
                converted.outcome,
                Outcome::Ready,
                "{stored}\n{:?}",
                converted.notes
            );
            assert_eq!(read(&converted.value), Some(filters), "{stored}");
        }
        None => {
            assert_ne!(converted.outcome, Outcome::Ready, "{stored}");
            assert_eq!(&converted.value, stored, "kept as it is");
        }
    }
}

/// The answer for one person: `plan` is `pro`, in cohort 5, and flag 17 is on for them.
/// Only for 0 % and 100 %, so without hashes. The order is that of `get_match`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    Off,
    On,
    Variant(&'static str),
    /// In the response with `failed`.
    Fails,
    /// Not in the response.
    LeftOut,
}
use Answer::{Fails, LeftOut, Off, On};

fn answer(stored: &Value) -> Answer {
    let Some(filters) = read(stored) else {
        return LeftOut;
    };
    if filters.feature_enrollment == Some(true) {
        // This person has `$feature_enrollment/k`.
        return On;
    }
    if filters
        .holdout
        .is_some_and(|h| h.exclusion_percentage >= 100.0)
    {
        return Answer::Variant("holdout");
    }
    for group in &filters.groups {
        let mut matches = true;
        for property in group.properties.iter().flatten() {
            let person = HashMap::from([("plan", "pro")]);
            let value = property.value.as_ref();
            matches &= match (&property.kind, property.operator) {
                (Kind::Cohort, operator) => {
                    let Some(id) = value.and_then(cohort_id) else {
                        return Fails;
                    };
                    match operator {
                        None | Some(Operator::In) => id == 5,
                        Some(Operator::NotIn) => id != 5,
                        Some(_) => false,
                    }
                }
                (Kind::Flag, Some(Operator::FlagEvaluatesTo)) => {
                    property.key == "17" && value == Some(&json!(true))
                }
                (Kind::Flag, _) => false,
                (_, None | Some(Operator::Exact)) => {
                    value.is_some_and(|v| Some(&v.as_str().unwrap()) == person.get(&*property.key))
                }
                (_, Some(Operator::In | Operator::NotIn | Operator::FlagEvaluatesTo)) => false,
                (_, other) => panic!("{other:?} is not needed here"),
            };
        }
        if matches && group.rollout_percentage.unwrap_or(100.0) >= 100.0 {
            let variants = filters.multivariate.map(|m| m.variants).unwrap_or_default();
            return match variants.first() {
                Some(first) if first.rollout_percentage >= 100.0 => Answer::Variant("first"),
                _ => On,
            };
        }
    }
    Off
}

fn convert(filters: &Value, column: Option<f64>) -> Conversion {
    convert_flag(FlagRow {
        filters,
        rollout_percentage: column,
        has_encrypted_payloads: false,
        old: OldForms::default(),
    })
}

/// Each stored form with PostHog's answer today, and where a note must be.
#[test]
fn answers_of_every_form() {
    let everyone = json!([{"properties": [], "rollout_percentage": 100}]);
    let with = |key: &str, value: Value| {
        let mut filters = json!({"groups": everyone});
        filters[key] = value;
        filters
    };
    let group = |group: Value| json!({"groups": [group]});
    let property = |property: Value| json!({"groups": [{"properties": [property]}]});
    let person = |operator: &str| json!({"key": "plan", "type": "person", "value": "pro", "operator": operator});
    let cohort = |id: Value, operator: &str| json!({"key": "id", "type": "cohort", "value": id, "operator": operator});
    let negated = |mut filter: Value| {
        filter["negation"] = true.into();
        property(filter)
    };

    let table = [
        // The oldest forms. Nobody reads them any more.
        (json!({}), Some(100.0), Off, "rollout_percentage"),
        (json!({}), None, Off, "groups"),
        (
            json!({"rollout_percentage": 100}),
            None,
            Off,
            "rollout_percentage",
        ),
        (
            json!({"properties": [person("exact")]}),
            Some(100.0),
            Off,
            "properties",
        ),
        (
            json!({"properties": {"plan": "pro"}}),
            None,
            Off,
            "properties",
        ),
        (
            json!({"groups": []}),
            Some(100.0),
            Off,
            "rollout_percentage",
        ),
        // Next to `groups`, which decide.
        (
            with("rollout_percentage", json!(0)),
            Some(0.0),
            On,
            "rollout_percentage",
        ),
        (
            with("properties", json!([person("is_not")])),
            None,
            On,
            "properties",
        ),
        // Replaced keys (fixture `holdout-legacy-groups`).
        (
            with(
                "holdout_groups",
                json!([{"variant": "holdout-1", "rollout_percentage": 100}]),
            ),
            None,
            On,
            "holdout_groups",
        ),
        (
            json!({"groups": [], "super_groups": [{"properties": [{"key": "$feature_enrollment/k"}]}]}),
            None,
            Off,
            "super_groups",
        ),
        // Their current names.
        (
            with("holdout", json!({"id": 1, "exclusion_percentage": 100})),
            None,
            Answer::Variant("holdout"),
            "",
        ),
        (
            json!({"groups": [], "feature_enrollment": true}),
            None,
            On,
            "groups",
        ),
        // Documents and lists that the server cannot read.
        (json!(null), Some(100.0), LeftOut, ""),
        (json!([]), None, LeftOut, ""),
        (
            json!(json!({"groups": everyone}).to_string()),
            None,
            LeftOut,
            "",
        ),
        (json!({"groups": null}), None, LeftOut, "groups"),
        (
            json!({"groups": everyone.to_string()}),
            None,
            LeftOut,
            "groups",
        ),
        (
            group(json!({"properties": {"plan": "pro"}})),
            None,
            LeftOut,
            "groups[0].properties",
        ),
        (json!({"groups": [null]}), None, LeftOut, "groups[0]"),
        (with("version", json!(2)), None, LeftOut, "version"),
        (with("version", json!(null)), None, LeftOut, "version"),
        (with("version", json!(1)), None, On, ""),
        // Numbers and booleans as text.
        (
            group(json!({"rollout_percentage": "100"})),
            None,
            LeftOut,
            "groups[0].rollout_percentage",
        ),
        (
            with("aggregation_group_type_index", json!("0")),
            None,
            LeftOut,
            "aggregation_group_type_index",
        ),
        (
            with("aggregation_group_type_index", json!(0.0)),
            None,
            LeftOut,
            "aggregation_group_type_index",
        ),
        (
            with("feature_enrollment", json!("true")),
            None,
            LeftOut,
            "feature_enrollment",
        ),
        (with("early_exit", json!(1)), None, LeftOut, "early_exit"),
        (
            group(json!({"variant": 1})),
            None,
            LeftOut,
            "groups[0].variant",
        ),
        // Percentages.
        (group(json!({})), None, On, ""),
        (group(json!({"rollout_percentage": null})), None, On, ""),
        (
            group(json!({"properties": null, "rollout_percentage": 150})),
            None,
            On,
            "groups[0].rollout_percentage",
        ),
        (
            group(json!({"rollout_percentage": -1})),
            None,
            Off,
            "groups[0].rollout_percentage",
        ),
        // Filters (fixtures `negation`, `operator-unknown`, `cohort-*`, `max-*`, `min-*`).
        (property(person("exact")), None, On, ""),
        (
            property(json!({"key": "plan", "type": "person", "value": "pro"})),
            None,
            On,
            "",
        ),
        (
            negated(person("exact")),
            None,
            On,
            "groups[0].properties[0].negation",
        ),
        (
            property(person("in")),
            None,
            Off,
            "groups[0].properties[0].operator",
        ),
        (
            property(person("not_in")),
            None,
            Off,
            "groups[0].properties[0].operator",
        ),
        (
            property(person("future_operator")),
            None,
            LeftOut,
            "groups[0].properties[0].operator",
        ),
        (
            property(json!({"key": "plan", "value": "pro"})),
            None,
            LeftOut,
            "groups[0].properties[0].type",
        ),
        (
            property(json!({"key": "plan", "value": "pro", "type": "event"})),
            None,
            LeftOut,
            "groups[0].properties[0].type",
        ),
        (
            property(json!({"type": "person", "value": "pro"})),
            None,
            LeftOut,
            "groups[0].properties[0].key",
        ),
        (property(cohort(json!(5), "in")), None, On, ""),
        (
            property(json!({"key": "id", "type": "cohort", "value": 5})),
            None,
            On,
            "",
        ),
        (
            property(cohort(json!("5"), "in")),
            None,
            On,
            "groups[0].properties[0].value",
        ),
        (property(cohort(json!(5), "not_in")), None, Off, ""),
        (
            property(cohort(json!(5), "exact")),
            None,
            Off,
            "groups[0].properties[0].operator",
        ),
        (
            negated(cohort(json!(5), "in")),
            None,
            On,
            "groups[0].properties[0].negation",
        ),
        (
            property(cohort(json!([5]), "in")),
            None,
            Fails,
            "groups[0].properties[0].value",
        ),
        (
            property(
                json!({"key": 17, "type": "flag", "value": true, "operator": "flag_evaluates_to"}),
            ),
            None,
            On,
            "groups[0].properties[0].key",
        ),
        (
            property(json!({"key": "17", "type": "flag", "value": true, "operator": "exact"})),
            None,
            Off,
            "groups[0].properties[0].operator",
        ),
        // Variants.
        (
            with(
                "multivariate",
                json!({"variants": [{"key": "first", "rollout_percentage": 100}]}),
            ),
            None,
            Answer::Variant("first"),
            "",
        ),
        (
            with("multivariate", json!({"variants": []})),
            None,
            On,
            "multivariate.variants",
        ),
        (
            with("multivariate", json!({})),
            None,
            LeftOut,
            "multivariate.variants",
        ),
        (
            with("multivariate", json!({"variants": null})),
            None,
            LeftOut,
            "multivariate.variants",
        ),
        (
            with("multivariate", json!({"variants": [{"key": "a"}]})),
            None,
            LeftOut,
            "multivariate.variants[0].rollout_percentage",
        ),
        (
            with(
                "multivariate",
                json!({"variants": [{"key": 1, "rollout_percentage": 1}]}),
            ),
            None,
            LeftOut,
            "multivariate.variants[0].key",
        ),
        (
            with("holdout", json!({"id": 1})),
            None,
            LeftOut,
            "holdout.exclusion_percentage",
        ),
        (with("holdout", json!({})), None, LeftOut, "holdout.id"),
        // Read by nobody.
        (with("multivariant", json!({})), None, On, "[key 1]"),
    ];
    for (stored, column, expected, noted) in table {
        let result = convert(&stored, column);
        assert_eq!(answer(&stored), expected, "{stored}");
        same_for_the_server(&stored, &result);
        if expected != LeftOut {
            assert_eq!(
                answer(&result.value),
                expected,
                "{stored}\n{}",
                result.value
            );
        }
        let all: Vec<_> = result.notes.iter().map(|n| n.path.as_str()).collect();
        if noted.is_empty() && expected != LeftOut {
            assert_eq!(all, Vec::<&str>::new(), "{stored}");
        } else {
            assert!(all.contains(&noted), "{stored}: {all:?}");
        }
    }
}

/// The owner can switch on what was off.
#[test]
fn old_columns_are_in_the_note() {
    let message = |result: &Conversion, path: &str| {
        let note = result.notes.iter().find(|n| n.path == path).unwrap();
        assert_eq!(note.kind, NoteKind::Lossy);
        note.message.clone()
    };
    let result = convert(
        &json!({"properties": [{"key": "a"}, {"key": "b"}]}),
        Some(12.5),
    );
    assert_eq!(result.value, json!({"groups": []}));
    let column = message(&result, "rollout_percentage");
    assert!(
        column.contains("held 12.5 %") && column.contains("off"),
        "{column}"
    );
    assert!(message(&result, "properties").contains("held 2 property filters"));
}

/// What `metadata.payload` is, from the fixtures `payload-object` and `payload-boolean`.
#[test]
fn payloads_stay_as_they_are() {
    let payloads = json!({"true": {"a": 1}, "a": "{\"a\": 1}", "b": "no json"});
    let stored = json!({"groups": [], "payloads": payloads});
    let result = convert(&stored, None);
    assert_eq!(result.value["payloads"], payloads);
    assert_eq!(
        paths(&result, NoteKind::Unsupported),
        ["groups", "payloads[key 1]", "payloads[key 2]"]
    );
    // Encrypted payloads are not JSON, and are not looked at.
    let row = FlagRow {
        filters: &stored,
        rollout_percentage: None,
        has_encrypted_payloads: true,
        old: OldForms::default(),
    };
    assert_eq!(paths(&convert_flag(row), NoteKind::Unsupported), ["groups"]);
}

fn fixtures(folder: &str) -> Vec<Value> {
    let folder = format!(
        "{}/../../fixtures/sdk/flags/{folder}",
        env!("CARGO_MANIFEST_DIR")
    );
    let files = fs::read_dir(folder).unwrap();
    let read = |file: fs::DirEntry| fs::read_to_string(file.path()).unwrap();
    files
        .map(|f| serde_json::from_str(&read(f.unwrap())).unwrap())
        .collect()
}

/// All flags on which PostHog's own server was run: each still reads the same.
#[test]
fn recorded_answers_of_the_server() {
    let (mut flags, mut answered) = (0, 0);
    for case in fixtures("evaluate") {
        for flag in case["input"]["flags"].as_array().unwrap() {
            let result = convert(&flag["filters"], None);
            same_for_the_server(&flag["filters"], &result);
            flags += 1;
            let key = flag["key"].as_str().unwrap();
            if case["expected"]["v2"]["flags"].get(key).is_some() {
                assert_eq!(result.outcome, Outcome::Ready, "{}", case["name"]);
                answered += 1;
            }
        }
    }
    assert!(flags >= 244 && answered >= 204, "{answered} of {flags}");
    let mut unreadable = 0;
    for case in fixtures("match") {
        let filters = json!({"groups": [{"properties": [case["input"]["filter"]]}]});
        let result = convert(&filters, None);
        same_for_the_server(&filters, &result);
        let refused = case["expected"].get("parse_error").is_some();
        assert_eq!(
            result.outcome == Outcome::KeptOnly,
            refused,
            "{}",
            case["name"]
        );
        unreadable += usize::from(refused);
    }
    assert!(unreadable >= 1);
}

/// What `random::flags` found once in many thousand cases.
#[test]
fn odd_values_read_like_the_server() {
    // `extra` with `flatten`: a list is not read as an object.
    for unreadable in [
        json!({"holdout": [0, 0]}),
        json!({"multivariate": [[]]}),
        json!({"multivariate": {"variants": [["a", null, 5]]}}),
        json!({"groups": [[]]}),
        json!({"groups": [[null, 100, null, null]]}),
        json!({"groups": [{"properties": [["a", 1, "exact", "person", null, null]]}]}),
    ] {
        assert!(read(&unreadable).is_none(), "{unreadable}");
        same_for_the_server(&unreadable, &convert(&unreadable, None));
    }
    let decimal = Value::from(31.025751740752998);
    let stored =
        json!({"groups": [{"properties": [{"key": decimal, "type": "person", "value": 1}]}]});
    let result = convert(&stored, None);
    let key = &result.value["groups"][0]["properties"][0]["key"];
    assert_eq!(key, "31.025751740752998");
    same_for_the_server(&stored, &result);
}

/// `cohort_models.rs`: a cohort as the flags server reads it.
#[derive(Debug, PartialEq, Deserialize)]
struct Cohort {
    properties: Tree,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Tree {
    #[serde(rename = "type")]
    kind: TreeKind,
    values: Vec<Item>,
}

#[derive(Debug, PartialEq, Deserialize)]
enum TreeKind {
    #[serde(rename = "AND", alias = "property")]
    And,
    #[serde(rename = "OR")]
    Or,
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(untagged)]
enum Item {
    Filter(Property),
    Group(Tree),
    Malformed(KnownType),
    Unsupported(IgnoredAny),
}

#[derive(Debug, PartialEq, Deserialize)]
struct KnownType {
    #[serde(rename = "type")]
    kind: Kind,
}

fn read_cohort(filters: &Value) -> Option<Cohort> {
    fn same(tree: &mut Tree) {
        for item in &mut tree.values {
            match item {
                Item::Group(tree) => same(tree),
                Item::Filter(filter) => {
                    filter.negation = Some(filter.negation.unwrap_or(false));
                    let cohort = filter.kind == Kind::Cohort;
                    let default = if cohort {
                        Operator::In
                    } else {
                        Operator::Exact
                    };
                    filter.operator = filter.operator.or(Some(default));
                    let id = filter.value.as_ref().filter(|_| cohort).and_then(cohort_id);
                    filter.value = id.map(Value::from).or(filter.value.take());
                }
                Item::Malformed(_) | Item::Unsupported(_) => {}
            }
        }
    }
    let mut cohort = Cohort::deserialize(filters).ok()?;
    same(&mut cohort.properties);
    Some(cohort)
}

/// Flags read the same from the converted `filters`, whatever the outcome is.
#[track_caller]
pub fn same_cohort_for_the_server(filters: &Value, converted: &Conversion) {
    if [json!(null), json!(""), json!([]), json!({})].contains(filters) || converted.value.is_null()
    {
        return;
    }
    assert_eq!(
        read_cohort(&converted.value["filters"]),
        read_cohort(filters),
        "{filters}"
    );
}

/// The answer of `evaluate_group` for the person of `answer`. `None` if the flag fails or
/// membership is unknown.
fn member(tree: &Tree) -> Option<bool> {
    let decisive = match tree.kind {
        TreeKind::Or => true,
        TreeKind::And => false,
        TreeKind::Unsupported => return None,
    };
    for item in &tree.values {
        let matches = match item {
            Item::Group(tree) => member(tree)?,
            Item::Unsupported(_) => false,
            Item::Malformed(_) => return None,
            Item::Filter(filter) => {
                let value = filter.value.as_ref();
                let matches = match (&filter.kind, filter.operator?) {
                    (Kind::Cohort, operator) => {
                        let inside = value.and_then(cohort_id)? == 5;
                        match operator {
                            Operator::In => inside,
                            Operator::NotIn => !inside,
                            _ => false,
                        }
                    }
                    (_, Operator::Exact) => match value? {
                        Value::Array(any) => any.contains(&json!("pro")),
                        one => one == "pro",
                    },
                    // The value as one text.
                    (_, Operator::Icontains) => {
                        let text = value?.as_str().map_or(value?.to_string(), str::to_owned);
                        "pro".contains(&text)
                    }
                    (_, Operator::In | Operator::NotIn) => false,
                    (_, other) => panic!("{other:?} is not needed here"),
                };
                matches != filter.negation?
            }
        };
        if matches == decisive {
            return Some(decisive);
        }
    }
    Some(!decisive)
}

/// Both readings of each stored condition, for a person with the plan `pro` who is in
/// cohort 5. Insights as in `unwrap_cohort` and `property_to_expr`, `None` for an error.
#[test]
fn cohort_conditions_for_insights_and_flags() {
    let person = |operator: &str, value: Value| json!({"type": "person", "key": "plan", "operator": operator, "value": value});
    let cohort = |extra: Value| {
        let mut leaf = json!({"type": "cohort", "key": "id", "value": 5});
        leaf.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        leaf
    };
    let (yes, no) = (Some(true), Some(false));
    let table = [
        // condition, insights, flags
        (person("exact", json!("pro")), yes, yes),
        (person("exact", json!(["pro", "free"])), yes, yes),
        (
            json!({"type": "person", "key": "plan", "value": "pro"}),
            yes,
            yes,
        ),
        (
            json!({"type": "person", "key": "plan", "value": "pro", "negation": true}),
            no,
            no,
        ),
        (
            json!({"type": "person", "key": "plan", "operator": "exact", "value": "pro", "negation": "true"}),
            no,
            None,
        ),
        (person("icontains", json!("pr")), yes, yes),
        (person("icontains", json!(["pr"])), yes, no),
        (person("in", json!(["pro"])), yes, no),
        (person("smells_like", json!("pro")), None, None),
        (cohort(json!({})), yes, yes),
        (cohort(json!({"value": "5"})), yes, yes),
        (cohort(json!({"value": 5.0})), yes, None),
        (cohort(json!({"value": [5]})), None, None),
        (cohort(json!({"negation": true})), no, no),
        (cohort(json!({"operator": "in"})), yes, yes),
        (cohort(json!({"operator": "in", "negation": true})), no, no),
        (cohort(json!({"operator": "not_in"})), no, no),
        (
            cohort(json!({"operator": "not_in", "negation": false})),
            no,
            no,
        ),
        (
            cohort(json!({"operator": "not_in", "negation": true})),
            no,
            yes,
        ),
        (cohort(json!({"operator": "exact"})), yes, no),
        (
            cohort(json!({"operator": "exact", "negation": true})),
            no,
            yes,
        ),
        (cohort(json!({"type": "static-cohort"})), yes, no),
        (
            cohort(json!({"type": "static-cohort", "operator": "not_in"})),
            yes,
            no,
        ),
        (
            cohort(json!({"type": "dynamic-cohort", "operator": "not_in", "negation": false})),
            yes,
            no,
        ),
        (cohort(json!({"type": "precalculated-cohort"})), yes, no),
        (json!({"key": "plan", "value": "pro"}), None, no),
        (
            json!({"type": "event", "key": "plan", "value": "pro"}),
            None,
            no,
        ),
    ];
    let convert = |filters: &Value| {
        convert_cohort(CohortRow {
            filters: Some(filters),
            ..Default::default()
        })
    };
    let flags = |filters: &Value| read_cohort(filters).and_then(|c| member(&c.properties));
    // Insights refuse a cohort with only negated conditions, so each stands next to this.
    let holds = person("exact", json!("pro"));
    for (leaf, insights, expected) in table {
        let stored = json!({"properties": {"type": "OR", "values": [{"type": "AND", "values": [holds, leaf]}]}});
        let result = convert(&stored);
        assert_eq!(flags(&stored), expected, "{leaf}");
        same_cohort_for_the_server(&stored, &result);
        assert_eq!(flags(&result.value["filters"]), expected, "{leaf}");
        assert_eq!(
            result.outcome == Outcome::Ready,
            insights.is_some(),
            "{leaf}"
        );
        let noted = result.notes.iter().any(|n| n.kind == NoteKind::Unsupported);
        assert_eq!(
            noted,
            insights != expected || insights.is_none(),
            "{leaf}: {:?}",
            result.notes
        );
        if insights != expected {
            assert_eq!(result.value["filters"], stored, "kept as it is");
        }
    }

    // The same for the tree around the conditions.
    let mut not = holds.clone();
    not["negation"] = true.into();
    let leaf = person("exact", json!("pro"));
    let not_in = cohort(json!({"operator": "not_in"}));
    let table = [
        // `not_in` negates as well.
        (json!({"type": "AND", "values": [not_in]}), None, no),
        (json!({"type": "OR", "values": [leaf, not_in]}), None, yes),
        (json!({"type": "AND", "values": [leaf]}), yes, yes),
        (json!({"type": "and", "values": [leaf]}), yes, None),
        (json!([leaf]), yes, None),
        // Only negated conditions, up to the top.
        (json!({"type": "AND", "values": [not]}), None, no),
        (json!({"type": "OR", "values": [leaf, not]}), None, yes),
        (json!([not]), None, None),
        (
            json!({"type": "AND", "values": [
            {"type": "AND", "values": [leaf]}, {"type": "OR", "values": [leaf, not]}]}),
            yes,
            yes,
        ),
        // Groups without conditions.
        (
            json!({"type": "AND", "values": [
            {"type": "AND", "values": [leaf]}, {"type": "AND", "values": []}]}),
            None,
            yes,
        ),
        (
            json!({"type": "AND", "values": [
            {"type": "AND", "values": [leaf]}, {"type": "OR", "values": []}]}),
            None,
            no,
        ),
        (json!({"type": "property", "values": [leaf]}), None, yes),
        (
            json!({"type": "OR", "values": [leaf, {"type": "AND", "values": [leaf]}]}),
            None,
            yes,
        ),
        (json!({"type": "AND", "values": [leaf, {}]}), None, no),
        (json!({"plan": "pro"}), None, None),
        (leaf.clone(), None, None),
        (
            json!(json!({"type": "AND", "values": [leaf]}).to_string()),
            None,
            None,
        ),
    ];
    for (properties, insights, expected) in table {
        let stored = json!({"properties": properties});
        let result = convert(&stored);
        assert_eq!(flags(&stored), expected, "{stored}");
        assert_eq!(result.value["filters"], stored, "kept as it is");
        assert_eq!(
            result.outcome == Outcome::Ready,
            insights.is_some(),
            "{stored}"
        );
        assert_eq!(
            result.notes.is_empty(),
            insights == expected && insights.is_some(),
            "{stored}"
        );
    }
    // Neither reader takes text for the whole column.
    let text = json!(json!({"properties": {"type": "AND", "values": [leaf]}}).to_string());
    assert_eq!(convert(&text).outcome, Outcome::Failed);
}

/// Flags see nobody in a cohort that had only `groups`, and the marker says so.
#[test]
fn old_groups_are_marked_for_flags() {
    let groups = json!([{"properties": {"plan": "pro"}}]);
    let convert = |filters: Option<&Value>| {
        convert_cohort(CohortRow {
            filters,
            groups: Some(&groups),
            ..Default::default()
        })
    };
    for blank in [None, Some(&json!(null)), Some(&json!({}))] {
        let result = convert(blank);
        assert_eq!(result.value["filters"]["from_legacy_groups"], true);
        assert!(paths(&result, NoteKind::Lossy).contains(&"groups"));
        // It survives another run, without news.
        let again = convert_cohort(CohortRow {
            filters: Some(&result.value["filters"]),
            ..Default::default()
        });
        assert_eq!((&again.value, again.notes.len()), (&result.value, 0));
    }
    let filters = json!({"properties": {"type": "AND", "values": [{"type": "cohort", "key": "id", "value": 5}]}});
    assert_eq!(convert(Some(&filters)).value["filters"], filters);
}

/// A source from before the migrations of PostHog that rewrite the old forms still reads
/// them, so they must go on to work.
#[test]
fn old_sources() {
    let all = OldForms {
        holdout_groups: true,
        super_groups: true,
    };
    let convert = |filters: &Value, old| {
        convert_flag(FlagRow {
            filters,
            rollout_percentage: None,
            has_encrypted_payloads: false,
            old,
        })
    };
    let joined = json!([{"properties": [{"key": "$feature_enrollment/k"}]}]);
    let stored = json!({"groups": [], "super_groups": joined,
        "holdout_groups": [{"variant": "holdout-7", "rollout_percentage": 10}]});
    let result = convert(&stored, all);
    let now = json!({"groups": [], "feature_enrollment": true,
        "holdout": {"id": 7, "exclusion_percentage": 10}});
    assert_eq!(result.value, now);
    assert_eq!(result.outcome, Outcome::Ready);
    assert_eq!(
        paths(&result, NoteKind::Changed),
        ["super_groups", "holdout_groups"]
    );
    assert_eq!(paths(&result, NoteKind::Lossy), Vec::<String>::new());
    assert_eq!(convert(&result.value, all).value, now);
    // Each on its own.
    let one = OldForms {
        holdout_groups: false,
        ..all
    };
    let result = convert(&stored, one);
    assert_eq!(
        result.value,
        json!({"groups": [], "feature_enrollment": true})
    );
    assert_eq!(paths(&result, NoteKind::Lossy), ["holdout_groups"]);
    // The new form wins, and what the update skips is skipped here.
    let holdout = json!({"id": 1, "exclusion_percentage": 5});
    let stored = json!({"groups": [], "super_groups": [], "holdout": holdout,
        "holdout_groups": [{"variant": "holdout-7"}]});
    assert_eq!(
        convert(&stored, all).value,
        json!({"groups": [], "holdout": holdout})
    );
    for odd in [
        json!([{"variant": "seven"}]),
        json!([1]),
        json!({"variant": "holdout-7"}),
    ] {
        let result = convert(&json!({"groups": [], "holdout_groups": odd}), all);
        assert_eq!(result.value, json!({"groups": []}));
    }
    let result = convert(&json!({"holdout_groups": [{"variant": "holdout-7"}]}), all);
    assert_eq!(
        result.value["holdout"],
        json!({"id": 7, "exclusion_percentage": 100})
    );
}

#[test]
fn which_sources_read_old_forms() {
    let of = |names: &[&str]| {
        let old = OldForms::of(names.iter().copied());
        (old.holdout_groups, old.super_groups)
    };
    assert_eq!(of(&["0001_initial", "1050_rename"]), (true, true));
    assert_eq!(
        of(&["0001_initial", "1051_backfill_holdout_format"]),
        (false, true)
    );
    let both = [
        "1051_backfill_holdout_format",
        "1078_backfill_feature_enrollment_fix",
    ];
    assert_eq!(of(&both), (false, false));
    assert_eq!(of(&["0001_squash_2026_09_07_initial"]), (false, false));
    assert_eq!(of(&[]), (false, false));
}
