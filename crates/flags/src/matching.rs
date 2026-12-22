//! One property filter against a set of properties, with PostHog's coercions.

use std::borrow::Cow;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::dates;

/// Bounds the time of a pattern with look-around or back-references, as in PostHog.
/// Other patterns run in linear time.
const BACKTRACK_LIMIT: usize = 10_000;
/// A step can read the whole text, so longer texts get fewer steps than in PostHog.
const FULL_LIMIT_LENGTH: usize = 512;
const LENGTH_FACTOR: usize = 8;
const PERSON_METADATA: &str = "__posthog_person_metadata__";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterKind {
    Person,
    PersonMetadata,
    Cohort,
    Group,
    Flag,
}

#[derive(Debug, Clone, Deserialize)]
struct RawFilter {
    #[serde(deserialize_with = "text_or_number")]
    key: String,
    value: Option<Value>,
    operator: Option<Operator>,
    #[serde(rename = "type")]
    kind: FilterKind,
    negation: Option<bool>,
    group_type_index: Option<i32>,
    /// Holds nothing. With it, serde does not read a list as a filter.
    #[serde(flatten)]
    _rest: serde::de::IgnoredAny,
}

/// A property filter of a flag or cohort. Its pattern is compiled once.
#[derive(Debug, Clone, Deserialize)]
#[serde(from = "RawFilter")]
pub struct PropertyFilter {
    pub key: String,
    pub value: Option<Value>,
    pub operator: Option<Operator>,
    pub kind: FilterKind,
    /// Honoured in cohorts only, as in PostHog.
    pub negation: bool,
    pub group_type_index: Option<i32>,
    pattern: Option<Pattern>,
}

impl From<RawFilter> for PropertyFilter {
    fn from(raw: RawFilter) -> Self {
        let has_pattern = matches!(raw.operator, Some(Operator::Regex | Operator::NotRegex));
        let pattern = raw.value.as_ref().filter(|_| has_pattern);
        let pattern = pattern.and_then(|value| Pattern::new(&text(value)));
        let key = match raw.kind {
            FilterKind::PersonMetadata => format!("{PERSON_METADATA}{}", raw.key),
            _ => raw.key,
        };
        Self {
            key,
            value: raw.value,
            operator: raw.operator,
            kind: raw.kind,
            negation: raw.negation.unwrap_or(false),
            group_type_index: raw.group_type_index,
            pattern,
        }
    }
}

pub(crate) fn text_or_number<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    match Value::deserialize(from)? {
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(serde::de::Error::custom("expected text or a number")),
    }
}

#[derive(Debug, Clone)]
struct Pattern {
    regex: fancy_regex::Regex,
    /// With lower limits, for texts that are up to 8, 64, ... times as long.
    for_long: [OnceLock<Option<fancy_regex::Regex>>; 4],
}

impl Pattern {
    /// None for an invalid pattern, which matches nothing.
    fn new(pattern: &str) -> Option<Self> {
        Some(Self {
            regex: compile(pattern, BACKTRACK_LIMIT)?,
            for_long: Default::default(),
        })
    }

    /// None if it takes too long.
    fn is_match(&self, text: &str) -> Option<bool> {
        let (mut length, mut limit) = (FULL_LIMIT_LENGTH, BACKTRACK_LIMIT);
        let mut regex = Some(&self.regex);
        for longer in &self.for_long {
            if text.len() <= length {
                break;
            }
            length *= LENGTH_FACTOR;
            limit /= LENGTH_FACTOR;
            regex = longer
                .get_or_init(|| compile(self.regex.as_str(), limit))
                .as_ref();
        }
        regex?.is_match(text).ok()
    }
}

fn compile(pattern: &str, limit: usize) -> Option<fancy_regex::Regex> {
    fancy_regex::RegexBuilder::new(pattern)
        .backtrack_limit(limit)
        .build()
        .ok()
}

pub fn is_valid_pattern(pattern: &str) -> bool {
    Pattern::new(pattern).is_some()
}

/// The key under which `created_at` of the person is found by `person_metadata` filters.
pub fn person_created_at_key() -> String {
    format!("{PERSON_METADATA}created_at")
}

/// Everything besides the filter and the properties that decides a match.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub timezone: Tz,
    pub now: DateTime<Utc>,
    /// `property_matching_version: 2`: `exact` compares text for true and false too.
    pub explicit_exact: bool,
    pub null_counts_as_not_set: bool,
}

/// The filter cannot be evaluated. PostHog treats that as no match.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{0}")]
pub struct MatchError(&'static str);

impl PropertyFilter {
    /// Whether the properties match. `negation` is up to the caller.
    pub fn matches(
        &self,
        properties: &Map<String, Value>,
        settings: &Settings,
    ) -> Result<bool, MatchError> {
        use Operator::*;
        let operator = self.operator.unwrap_or(Exact);
        let property = properties.get(&self.key);
        if let IsSet | IsNotSet = operator {
            let set = match property {
                Some(Value::Null) => !settings.null_counts_as_not_set,
                other => other.is_some(),
            };
            return Ok(set == (operator == IsSet));
        }
        let Some(filter) = &self.value else {
            return Ok(false);
        };
        if let Between | NotBetween = operator {
            return between(filter, property, operator == NotBetween);
        }
        if let In | NotIn | FlagEvaluatesTo = operator {
            return Err(MatchError("the operator is for cohorts or flags"));
        }
        let Some(property) = property else {
            return Ok(matches!(
                operator,
                IsNot | NotIcontains | NotIcontainsMulti | NotStartsWith | NotEndsWith | NotRegex
            ));
        };
        match operator {
            Exact => Ok(equals(filter, property, settings.explicit_exact)),
            IsNot => Ok(!equals(filter, property, settings.explicit_exact)),
            Icontains => Ok(lower(property).contains(&lower(filter))),
            NotIcontains => Ok(!lower(property).contains(&lower(filter))),
            StartsWith => Ok(lower(property).starts_with(&lower(filter))),
            NotStartsWith => Ok(!lower(property).starts_with(&lower(filter))),
            EndsWith => Ok(lower(property).ends_with(&lower(filter))),
            NotEndsWith => Ok(!lower(property).ends_with(&lower(filter))),
            IcontainsMulti => Ok(contains_any(filter, property)),
            NotIcontainsMulti => Ok(!contains_any(filter, property)),
            Regex | NotRegex => {
                let Some(pattern) = &self.pattern else {
                    return Ok(false);
                };
                let found = pattern.is_match(&text(property));
                let found = found.ok_or(MatchError("the pattern takes too long"))?;
                Ok(found == (operator == Regex))
            }
            Gt | Gte | Lt | Lte => {
                let property = number(property).ok_or(MatchError("value is not a number"))?;
                let filter = number(filter).ok_or(MatchError("filter value is not a number"))?;
                Ok(match operator {
                    Gt => property > filter,
                    Gte => property >= filter,
                    Lt => property < filter,
                    _ => property <= filter,
                })
            }
            SemverGt | SemverGte | SemverLt | SemverLte | SemverEq | SemverNeq => {
                let Some(property) = version(property) else {
                    return Ok(false);
                };
                let filter = version(filter);
                let filter = filter.ok_or(MatchError("filter value is not a valid semver"))?;
                Ok(match operator {
                    SemverGt => property > filter,
                    SemverGte => property >= filter,
                    SemverLt => property < filter,
                    SemverLte => property <= filter,
                    SemverEq => property == filter,
                    _ => property != filter,
                })
            }
            SemverTilde | SemverCaret | SemverWildcard => {
                let Some(property) = version(property) else {
                    return Ok(false);
                };
                let range = version_range(&text(filter), operator);
                let range = range.ok_or(MatchError("filter value is not a semver range"))?;
                Ok(range.matches(&property))
            }
            IsDateExact | IsDateAfter | IsDateBefore => {
                let Settings { timezone, now, .. } = *settings;
                let property = dates::from_property(property, timezone, now);
                let filter = filter.as_str();
                let filter = filter.and_then(|filter| dates::from_text(filter, timezone, now));
                let (Some(property), Some(filter)) = (property, filter) else {
                    return Ok(false);
                };
                Ok(match operator {
                    IsDateExact => property == filter,
                    IsDateAfter => property > filter,
                    _ => property < filter,
                })
            }
            IsSet | IsNotSet | Between | NotBetween | In | NotIn | FlagEvaluatesTo => {
                Err(MatchError("the operator is handled above"))
            }
        }
    }
}

/// Text as it is, anything else as JSON.
fn text(value: &Value) -> Cow<'_, str> {
    match value {
        Value::String(text) => Cow::Borrowed(text),
        other => Cow::Owned(other.to_string()),
    }
}

/// `É` stays as it is: only `equals` knows other letters than ASCII.
fn lower(value: &Value) -> String {
    text(value).to_ascii_lowercase()
}

fn contains_any(filter: &Value, property: &Value) -> bool {
    let property = lower(property);
    match filter {
        Value::Array(values) => values.iter().any(|value| property.contains(&lower(value))),
        single => property.contains(&lower(single)),
    }
}

fn equals(filter: &Value, property: &Value, explicit: bool) -> bool {
    if !explicit && is_boolean_like(filter) {
        return is_truthy(filter) == is_truthy(property);
    }
    let property_text = text(property);
    match filter {
        Value::Array(values) if values.is_empty() => is_truthy(property),
        Value::Array(values) => values
            .iter()
            .any(|value| same_text(&text(value), &property_text)),
        single => same_text(&text(single), &property_text),
    }
}

fn same_text(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.to_lowercase() == b.to_lowercase()
}

fn is_boolean_like(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::String(text) => {
            text.eq_ignore_ascii_case("true") || text.eq_ignore_ascii_case("false")
        }
        Value::Array(values) => values.iter().all(is_boolean_like),
        _ => false,
    }
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::String(text) => text.eq_ignore_ascii_case("true"),
        Value::Array(values) => values.iter().all(is_truthy),
        _ => false,
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        other => text(other).parse().ok(),
    }
}

fn between(filter: &Value, property: Option<&Value>, negated: bool) -> Result<bool, MatchError> {
    let Some([low, high]) = filter.as_array().map(Vec::as_slice) else {
        return Err(MatchError("a range needs two elements"));
    };
    let bound = |value| number(value).filter(|bound| !bound.is_nan());
    let (Some(low), Some(high)) = (bound(low), bound(high)) else {
        return Err(MatchError("a range needs numbers"));
    };
    if low > high {
        return Err(MatchError("a range needs its lower end first"));
    }
    match property.and_then(number) {
        None => Ok(negated),
        Some(value) if value.is_nan() => Ok(false),
        Some(value) => Ok((low..=high).contains(&value) != negated),
    }
}

fn without_prefix(version: &str) -> &str {
    version.strip_prefix('v').unwrap_or(version).trim()
}

fn without_leading_zeros(part: &str) -> &str {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return part;
    }
    match part.trim_start_matches('0') {
        "" => "0",
        rest => rest,
    }
}

/// `v01.2-beta` as `1.2.0-beta`.
fn canonical_version(version: &str) -> String {
    let version = without_prefix(version);
    let (core, suffix) = version.split_at(version.find(['-', '+']).unwrap_or(version.len()));
    let mut parts: Vec<_> = core.split('.').map(without_leading_zeros).collect();
    while parts.len() < 3 {
        parts.push("0");
    }
    parts.join(".") + suffix
}

fn version(value: &Value) -> Option<Version> {
    Version::parse(&canonical_version(&text(value))).ok()
}

fn version_range(filter: &str, operator: Operator) -> Option<VersionReq> {
    let range = match operator {
        Operator::SemverTilde => format!("~{}", canonical_version(filter)),
        Operator::SemverCaret => format!("^{}", canonical_version(filter)),
        _ => {
            let parts = without_prefix(filter).split('.').map(without_leading_zeros);
            parts.collect::<Vec<_>>().join(".").replace('*', "x")
        }
    };
    VersionReq::parse(&range).ok()
}

/// Whether PostHog's API accepts this as the value of a semver filter.
pub fn is_valid_version(value: &str, operator: Operator) -> bool {
    let value = match operator {
        Operator::SemverWildcard => value.trim_end_matches(['.', '*']),
        _ => value,
    };
    let core = without_prefix(value);
    let core = core.split(['-', '+']).next().unwrap_or_default();
    core.split('.').all(|part| part.parse::<u64>().is_ok())
}
