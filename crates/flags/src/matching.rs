//! One property filter against a set of properties, with PostHog's coercions.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use semver::{Version, VersionReq};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::dates;

/// Bounds the time of a pattern with look-around or back-references, as in PostHog.
/// Other patterns run in linear time.
const BACKTRACK_LIMIT: usize = 10_000;
/// A step can read the whole text, so longer texts than this get fewer steps than in
/// PostHog. There, 10,000 steps are too few for most patterns on them anyway.
const FULL_LIMIT_LENGTH: usize = 16 * 1024;
const LENGTH_FACTOR: usize = 16;
/// The pattern itself and its copies with fewer steps, see [`Pattern`].
const COPIES: usize = 3;
/// Of one compiled part of a pattern. PostHog has the same limit, the default of the
/// library, and a pattern above it, such as `\w{250}`, matches nothing, like an invalid one.
const MAX_PATTERN_SIZE: usize = 10 * 1024 * 1024;
/// The size of a pattern is not known, only which limit it passes. Each failed attempt
/// costs as much as its limit, so all together cost little more than the last.
const PATTERN_SIZES: [usize; 6] = [
    16 * 1024,
    64 * 1024,
    256 * 1024,
    1024 * 1024,
    4 * 1024 * 1024,
    MAX_PATTERN_SIZE,
];
/// To find out that a pattern is above the limit takes about a tenth of a second.
const COST_OF_TOO_LARGE: usize = 1024 * 1024;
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
    /// Compiled by [`PropertyFilter::prepare`], or when it is first needed.
    pattern: OnceLock<Option<Arc<Pattern>>>,
}

impl From<RawFilter> for PropertyFilter {
    fn from(raw: RawFilter) -> Self {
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
            pattern: OnceLock::new(),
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
    /// Only of a pattern that backtracks: with fewer steps, for texts that are up to 16
    /// times as long, and for longer ones. Made with the pattern, so that no request has
    /// to wait for them and their memory is counted.
    for_long: Option<[fancy_regex::Regex; COPIES - 1]>,
}

/// Why there is no compiled pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    Invalid,
    /// Above PostHog's limit, so PostHog treats it as an invalid one.
    TooLarge,
    /// It needs more memory than the caller allows.
    NotAllowed,
}

/// The compiled patterns of a team. Filters with the same text share one.
#[derive(Debug)]
pub struct Patterns {
    compiled: HashMap<String, Option<Arc<Pattern>>>,
    /// About how much memory more may take.
    left: usize,
}

impl Patterns {
    pub fn new(allowed: usize) -> Self {
        Self {
            compiled: HashMap::new(),
            left: allowed,
        }
    }

    pub fn left(&self) -> usize {
        self.left
    }

    /// None if the pattern would take more than `allowed` or than what is left.
    fn get(&mut self, text: &str, allowed: usize) -> Option<Option<Arc<Pattern>>> {
        if let Some(known) = self.compiled.get(text) {
            return Some(known.clone());
        }
        let (pattern, cost) = match Pattern::new(text, allowed.min(self.left)) {
            Ok((pattern, size)) => (Some(Arc::new(pattern)), size),
            Err(PatternError::Invalid) => (None, 0),
            Err(PatternError::TooLarge) => (None, COST_OF_TOO_LARGE),
            Err(PatternError::NotAllowed) => {
                // The attempt took time too.
                self.left -= self.left / 8;
                return None;
            }
        };
        if cost > allowed.min(self.left) {
            return None;
        }
        self.left -= cost;
        self.compiled.insert(text.to_owned(), pattern.clone());
        Some(pattern)
    }
}

/// What is known of a pattern before it is compiled.
#[derive(Debug, Default)]
struct Estimate {
    /// About the most memory that all compiled parts take together.
    memory: usize,
    /// The most parts that are compiled on their own. The size limit is for each.
    parts: usize,
    /// It runs step by step and not in linear time.
    backtracks: bool,
    /// A look-behind of varying length, which the library compiles without a limit.
    unlimited: bool,
}

impl Estimate {
    fn new(pattern: &str) -> Result<Self, PatternError> {
        let tree = fancy_regex::Expr::parse_tree(pattern).map_err(|_| PatternError::Invalid)?;
        let mut estimate = Self::default();
        estimate.memory = estimate.add(&tree.expr);
        if !estimate.backtracks {
            estimate.parts = 1;
        }
        Ok(estimate)
    }

    /// Counts the expression, and returns about how much memory it takes. The library
    /// limits how deep expressions are nested.
    fn add(&mut self, expression: &fancy_regex::Expr) -> usize {
        use fancy_regex::{Assertion, Expr, LookAround};
        const NODE: usize = 256;
        let children = match expression {
            Expr::Concat(children) | Expr::Alt(children) => {
                let children = children.iter().map(|child| self.add(child));
                children.fold(0, usize::saturating_add)
            }
            Expr::Group(child) => self.add(child),
            Expr::Repeat { child, lo, hi, .. } => {
                let most = match *hi {
                    // The last copy repeats itself.
                    usize::MAX => *lo,
                    hi => hi.max(*lo),
                };
                self.add(child).saturating_mul(most.max(1))
            }
            Expr::LookAround(child, direction) => {
                self.backtracks = true;
                let behind = matches!(
                    direction,
                    LookAround::LookBehind | LookAround::LookBehindNeg
                );
                self.unlimited |= behind && !matches!(**child, Expr::Literal { .. });
                self.add(child)
            }
            Expr::AtomicGroup(child) => {
                self.backtracks = true;
                self.add(child)
            }
            Expr::Conditional {
                condition,
                true_branch,
                false_branch,
            } => {
                self.backtracks = true;
                let children = [condition, true_branch, false_branch];
                let children = children.map(|child| self.add(child));
                children.into_iter().fold(0, usize::saturating_add)
            }
            leaf => {
                self.parts += 1;
                match leaf {
                    Expr::Literal { val, casei } => val.len() * if *casei { 512 } else { 64 },
                    // Letters and digits of all languages are long lists of ranges.
                    Expr::Delegate { inner, .. } => {
                        let count = |classes: &[&str]| -> usize {
                            let found = classes.iter().map(|it| inner.matches(it).count());
                            found.sum()
                        };
                        match count(&["\\w", "\\W", "\\p", "\\P", "[:"]) {
                            // All characters but some.
                            0 => {
                                8 * 1024 * (1 + 2 * count(&["\\D", "\\S", "[^"]))
                                    + 256 * inner.len()
                            }
                            large => 64 * 1024 * large,
                        }
                    }
                    Expr::Any { .. } => 4 * 1024,
                    Expr::Empty => 0,
                    Expr::Assertion(assertion) => {
                        self.backtracks |= !matches!(
                            assertion,
                            Assertion::StartText
                                | Assertion::EndText
                                | Assertion::StartLine { .. }
                                | Assertion::EndLine { .. }
                        );
                        0
                    }
                    // References to groups, calls of them, `\K` and `\G`.
                    _ => {
                        self.backtracks = true;
                        0
                    }
                }
            }
        };
        children.saturating_add(NODE)
    }

    /// The limits with which to compile it, until it passes one. The library ignores the
    /// limit if the pattern backtracks: each part then has the default, which is the last.
    fn limits(&self) -> &'static [usize] {
        match self.backtracks {
            true => &PATTERN_SIZES[PATTERN_SIZES.len() - 1..],
            false => &PATTERN_SIZES,
        }
    }

    /// About the memory of the pattern when each part passes this limit.
    fn within(&self, limit: usize) -> usize {
        let most = match self.unlimited {
            true => self.memory,
            false => self.memory.min(limit.saturating_mul(self.parts)),
        };
        let copies = if self.backtracks { COPIES } else { 1 };
        most.max(PATTERN_SIZES[0]).saturating_mul(copies)
    }
}

impl Pattern {
    /// The pattern and about how much memory it takes, at most `allowed`.
    fn new(pattern: &str, allowed: usize) -> Result<(Self, usize), PatternError> {
        let estimate = Estimate::new(pattern)?;
        for &limit in estimate.limits() {
            let size = estimate.within(limit);
            // Before it is compiled, so that this cannot fill the memory either.
            if size > allowed {
                return Err(PatternError::NotAllowed);
            }
            let regex = match compile(pattern, BACKTRACK_LIMIT, limit) {
                Err(PatternError::TooLarge) => continue,
                other => other?,
            };
            let fewer = |steps| compile(pattern, steps, limit);
            let for_long = match estimate.backtracks {
                true => Some([
                    fewer(BACKTRACK_LIMIT / LENGTH_FACTOR)?,
                    fewer(BACKTRACK_LIMIT / LENGTH_FACTOR / LENGTH_FACTOR)?,
                ]),
                false => None,
            };
            return Ok((Self { regex, for_long }, size));
        }
        Err(PatternError::TooLarge)
    }

    /// None if it takes too long.
    fn is_match(&self, text: &str) -> Option<bool> {
        let regex = match &self.for_long {
            Some([_, longest]) if text.len() > FULL_LIMIT_LENGTH * LENGTH_FACTOR => longest,
            Some([longer, _]) if text.len() > FULL_LIMIT_LENGTH => longer,
            _ => &self.regex,
        };
        regex.is_match(text).ok()
    }
}

fn compile(pattern: &str, steps: usize, size: usize) -> Result<fancy_regex::Regex, PatternError> {
    use fancy_regex::{CompileError, Error};
    let regex = fancy_regex::RegexBuilder::new(pattern)
        .backtrack_limit(steps)
        .delegate_size_limit(size)
        .build();
    regex.map_err(|error| match error {
        Error::CompileError(error) => match *error {
            CompileError::InnerError(error) if error.size_limit().is_some() => {
                PatternError::TooLarge
            }
            _ => PatternError::Invalid,
        },
        _ => PatternError::Invalid,
    })
}

/// About how much memory the pattern takes, if that is at most `allowed`.
pub fn pattern_size(pattern: &str, allowed: usize) -> Result<usize, PatternError> {
    Pattern::new(pattern, allowed).map(|(_, size)| size)
}

/// About the most memory that a pattern can take. Compiles nothing.
pub fn most_memory(pattern: &Value) -> usize {
    let estimate = Estimate::new(&text(pattern));
    estimate.map_or(0, |estimate| estimate.within(MAX_PATTERN_SIZE))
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
    fn has_pattern(&self) -> bool {
        matches!(self.operator, Some(Operator::Regex | Operator::NotRegex))
    }

    /// Compiles the pattern, if there is one. None if it takes more than `allowed`, or
    /// than what is left: then the filter must not be used.
    pub fn prepare(&self, patterns: &mut Patterns, allowed: usize) -> Option<()> {
        if let Some(value) = self.value.as_ref().filter(|_| self.has_pattern()) {
            let pattern = patterns.get(&text(value), allowed)?;
            // If it is there already, it is the same.
            let _ = self.pattern.set(pattern);
        }
        Some(())
    }

    /// Whether the properties match. `negation` is up to the caller.
    pub fn matches(
        &self,
        properties: &Map<String, Value>,
        settings: &Settings,
    ) -> Result<bool, MatchError> {
        self.matches_value(properties.get(&self.key), settings)
    }

    /// The same for the value of its property.
    pub fn matches_value(
        &self,
        property: Option<&Value>,
        settings: &Settings,
    ) -> Result<bool, MatchError> {
        use Operator::*;
        let operator = self.operator.unwrap_or(Exact);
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
                let pattern = self.pattern.get_or_init(|| {
                    let pattern = Pattern::new(&text(filter), usize::MAX);
                    pattern.ok().map(|(pattern, _)| Arc::new(pattern))
                });
                let Some(pattern) = pattern else {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Too low an estimate would let patterns take more memory than allowed.
    #[test]
    fn estimates() {
        for pattern in [
            "\\w{20}",
            "\\W{20}",
            "[\\w.-]{1,64}@[\\w-]+\\.com",
            "[\\W\\d]{20}",
            "\\p{L}{10}",
            "[^\\p{L}\\p{N}]{10}",
            "[[:alpha:]]{50}",
            "(?i)k{100}",
            "(?i)[a-zäöü]{100}",
            "\\w+",
            "\\w{3,}",
            "[\\w.-]+@[\\w-]+",
            "\\d{50}",
            "\\D{50}",
            "\\S{100}",
            "[^a]{100}",
            "[\\s\\S]{100}",
            ".{1,200}",
            "(?s).{1,200}",
            "(abc|def){100}",
            "\\w+@d0\\.com|\\w+@d1\\.com|\\w+@d2\\.com",
        ] {
            let estimate = Estimate::new(pattern).unwrap();
            assert!(!estimate.backtracks, "{pattern}");
            // The smallest limit that it passes.
            let (mut low, mut high) = (0, MAX_PATTERN_SIZE);
            while high - low > 1024 {
                let middle = (low + high) / 2;
                match compile(pattern, 1, middle) {
                    Ok(_) => high = middle,
                    Err(_) => low = middle,
                }
            }
            println!("{pattern}: needs {high}, estimated {}", estimate.memory);
            assert!(estimate.memory.max(1024) >= high, "{pattern}: {high}");
        }
        // Parts of a pattern that backtracks have no limit of their own, so what they need
        // must be counted without a try. There are three copies.
        for (pattern, part) in [("(?!y)\\w{20}", "\\w{20}"), ("(\\w)\\1", "\\w")] {
            let (_, size) = Pattern::new(pattern, usize::MAX).unwrap();
            let needed = (0..200).map(|index| index * 16 * 1024);
            let needed = needed
                .into_iter()
                .find(|&limit| compile(part, 1, limit).is_ok());
            assert!(size >= 3 * needed.unwrap(), "{pattern}: {size}");
        }
        for pattern in [
            "a(?=b)",
            "(?<!a)b",
            "(a)\\1",
            "(?>a)b",
            "\\Ka",
            "\\Ga",
            "\\ba",
            "(a)?(?(1)b|c)",
        ] {
            assert!(Estimate::new(pattern).unwrap().backtracks, "{pattern}");
            assert!(Pattern::new(pattern, usize::MAX).is_ok(), "{pattern}");
        }
    }
}
