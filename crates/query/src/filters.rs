//! Property filters of insights, cohorts and dashboards, as HogQL conditions.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::dates::{Clock, DateRange};
use crate::hogql::ast::{CompareOp, Constant, ExprKind};
use crate::hogql::build::*;
use crate::hogql::error::{Error, Result, Span};
use crate::hogql::{Action, Environment, ast::Expr, parse_expr};
use crate::selector;

/// What a row is where the filter is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Event,
    Person,
    Group,
    Session,
}

/// What filters depend on besides their text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rules<'a> {
    pub clock: Clock,
    /// See [`Environment::path_cleaning`].
    pub path_cleaning: &'a [(String, String)],
    /// See `Team::person_names`.
    pub person_names: &'a [String],
    pub actions: &'a [Action],
}

impl<'a> Rules<'a> {
    pub(crate) fn new(env: &'a Environment, now: DateTime<Utc>) -> Self {
        Self {
            clock: Clock {
                now,
                timezone: env.timezone,
                week_starts_monday: env.week_starts_monday,
            },
            path_cleaning: &env.path_cleaning,
            person_names: &env.person_names,
            actions: &env.actions,
        }
    }
}

/// What `{filters}` stands for in a query.
#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub dates: DateRange,
    /// For `{filters.previous}`.
    pub previous: Option<DateRange>,
    /// Property filters, in PostHog's format.
    pub properties: Value,
    /// The filters of the team for its own people, if they are left out.
    pub test_accounts: Value,
}

impl Filters {
    /// The condition for rows with their time in the column `time`.
    pub(crate) fn condition(
        &self,
        dates: &DateRange,
        scope: Scope,
        time: &str,
        rules: &Rules,
    ) -> Result<Expr> {
        let mut all = date_conditions(dates, &field([time]));
        for filter in [&self.properties, &self.test_accounts] {
            if !is_empty(filter) {
                all.push(properties(filter, scope, rules)?);
            }
        }
        Ok(and(all))
    }

    /// The condition for `{filters(joined AS timestamp, plan AS 'plan')}`, by PostHog's
    /// rules: `timestamp` is what the dates are about, and every other key is that of a
    /// property filter. `null AS key` leaves out what is about this key. A filter without
    /// its key is an error, since the numbers would look filtered and would not be.
    pub(crate) fn bound(
        &self,
        dates: &DateRange,
        pairs: &[[Expr; 2]],
        rules: &Rules,
    ) -> Result<Expr> {
        let mut all = Vec::new();
        if dates.from.is_some() || dates.to.is_some() {
            let time = bound_to(pairs, "timestamp").ok_or_else(|| {
                wrong("A date range is set, but `{filters(...)}` has no column for it.").suggest(
                    "Add `my_column AS timestamp`, or `null AS timestamp` to ignore the dates.",
                )
            })?;
            if !is_null(time) {
                all.extend(date_conditions(dates, time));
            }
        }
        for (filter, whose) in [
            (&self.properties, "The filter"),
            (&self.test_accounts, "The filter for test accounts"),
        ] {
            if !is_empty(filter) {
                let one = |property: &Property| single_bound(property, pairs, whose, rules);
                all.push(nested(filter, &one, 0)?);
            }
        }
        // Filters that are left out.
        all.retain(|expr| !matches!(expr.kind, ExprKind::Constant(Constant::Bool(true))));
        Ok(and(all))
    }

    /// How many parts the filters have, for limits.
    pub(crate) fn size(&self) -> usize {
        fn parts(value: &Value) -> usize {
            1 + match value {
                Value::Array(list) => list.iter().map(parts).sum::<usize>(),
                Value::Object(map) => map.values().map(parts).sum::<usize>(),
                _ => 0,
            }
        }
        // Two for the dates.
        2 + parts(&self.properties) + parts(&self.test_accounts)
    }
}

/// The expression for a key. The list has the key, as a text, before each expression.
fn bound_to<'a>(pairs: &'a [[Expr; 2]], key: &str) -> Option<&'a Expr> {
    let is_it = |name: &Expr| matches!(&name.kind, ExprKind::Constant(Constant::String(name)) if name == key);
    let found = pairs.iter().find(|[name, _]| is_it(name));
    found.map(|[_, value]| value)
}

fn is_null(expr: &Expr) -> bool {
    matches!(expr.kind, ExprKind::Constant(Constant::Null))
}

/// `time` is within the range.
pub fn date_conditions(range: &DateRange, time: &Expr) -> Vec<Expr> {
    let before = match range.to_inclusive {
        true => CompareOp::LtEq,
        false => CompareOp::Lt,
    };
    let from = range
        .from
        .map(|from| compare(CompareOp::GtEq, time.clone(), from));
    let to = range.to.map(|to| compare(before, time.clone(), to));
    from.into_iter().chain(to).collect()
}

pub(crate) fn is_empty(filter: &Value) -> bool {
    match filter {
        Value::Null => true,
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

pub(crate) fn wrong(message: impl Into<String>) -> Error {
    Error::new(message, Span::default())
}

#[derive(Deserialize)]
struct Property {
    #[serde(default)]
    key: Value,
    #[serde(default)]
    value: Value,
    #[serde(default)]
    operator: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    group_type_index: Option<u8>,
    /// Only for cohorts. Old filters have it as text or a number.
    #[serde(default)]
    negation: Value,
    #[serde(default, flatten)]
    behavior: Behavior,
}

/// More of a filter on what people did. Numbers can be text.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Behavior {
    event_type: Option<String>,
    operator_value: Value,
    time_value: Value,
    time_interval: Option<String>,
    explicit_datetime: Option<String>,
    explicit_datetime_to: Option<String>,
    event_filters: Value,
}

/// One filter, a list of which all must hold, or a group:
/// `{"type": "OR", "values": [...]}`. The columns have no table: see `Target::filter`.
pub(crate) fn properties(filter: &Value, scope: Scope, rules: &Rules) -> Result<Expr> {
    nested(filter, &|property| single(property, scope, rules), 0)
}

/// Fails if a filter is not complete or of a kind that we do not know. [`properties`] leaves such
/// ones out as PostHog does, which is wrong where that would give away more than was asked for.
pub fn check_complete(filter: &Value) -> Result<()> {
    let check = |property: &Property| {
        let kind = property.kind.as_deref().unwrap_or("event");
        let operator = property.operator.as_deref().unwrap_or("exact");
        match kind == "behavioral" || is_complete(property, kind, operator) {
            true => Ok(true.into()),
            false => Err(wrong(format!(
                "A filter of type `{kind}` is not complete or not known."
            ))),
        }
    };
    nested(filter, &check, 0).map(drop)
}

/// `one` makes the condition of a single filter.
fn nested(filter: &Value, one: &dyn Fn(&Property) -> Result<Expr>, depth: usize) -> Result<Expr> {
    if depth > 20 {
        return Err(wrong("The property filters are nested too deeply."));
    }
    let list = |items: &[Value]| {
        let items = items.iter().filter(|item| !is_empty(item));
        let items = items.map(|item| nested(item, one, depth + 1));
        items.collect::<Result<Vec<_>>>()
    };
    match filter {
        Value::Array(items) => Ok(and(list(items)?)),
        Value::Object(map) => match map.get("values") {
            Some(Value::Array(items)) => {
                let items = list(items)?;
                let any = map.get("type").and_then(Value::as_str);
                let any = any.is_some_and(|kind| kind.eq_ignore_ascii_case("or"));
                // An empty group is no condition.
                match any && !items.is_empty() {
                    true => Ok(or(items)),
                    false => Ok(and(items)),
                }
            }
            _ if is_empty(filter) => Ok(true.into()),
            _ => {
                let property = Property::deserialize(filter)
                    .map_err(|_| wrong("A property filter has the wrong format."))?;
                one(&property)
            }
        },
        Value::Null => Ok(true.into()),
        _ => Err(wrong("Property filters must be a list or an object.")),
    }
}

fn is_negative(operator: &str) -> bool {
    let others = ["is_not", "semver_neq", "is_cleaned_path_not_exact"];
    operator.starts_with("not_") || others.contains(&operator)
}

/// All types of filters in PostHog. Others are ignored there, and so are these if a
/// part is missing, which happens in saved insights.
const TYPES: [&str; 26] = [
    "event",
    "event_metadata",
    "feature",
    "person",
    "person_metadata",
    "data_warehouse",
    "data_warehouse_person_property",
    "error_tracking_issue",
    "cohort",
    "element",
    "static-cohort",
    "dynamic-cohort",
    "precalculated-cohort",
    "group",
    "recording",
    "log_entry",
    "log",
    "log_attribute",
    "log_resource_attribute",
    "metric_attribute",
    "span",
    "span_attribute",
    "span_resource_attribute",
    "session",
    "hogql",
    "workflow_variable",
];

fn is_complete(property: &Property, kind: &str, operator: &str) -> bool {
    let value = !property.value.is_null() || ["is_set", "is_not_set"].contains(&operator);
    let group = kind != "group" || property.group_type_index.is_some();
    TYPES.contains(&kind) && !property.key.is_null() && (kind == "hogql" || value) && group
}

/// Lists of texts.
const EXCEPTION_LISTS: [&str; 4] = [
    "$exception_types",
    "$exception_values",
    "$exception_sources",
    "$exception_functions",
];

fn is_yes(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() == Some(1.0),
        Value::String(text) => {
            let text = text.trim().to_ascii_lowercase();
            ["true", "t", "yes", "y", "on", "1"].contains(&text.as_str())
        }
        _ => false,
    }
}

/// As text: numbers without `.0`.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => match number.as_f64() {
            Some(float) if number.as_i64().is_none() => float.to_string(),
            _ => number.to_string(),
        },
        other => other.to_string(),
    }
}

/// A JSON value as a constant.
pub fn constant(value: &Value) -> Result<Expr> {
    Ok(match value {
        Value::Null => null(),
        Value::Bool(value) => (*value).into(),
        Value::String(text) => text.as_str().into(),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(int), _) => int.into(),
            (None, Some(float)) => float.into(),
            _ => return Err(wrong(format!("The number {number} is too large."))),
        },
        Value::Array(items) => array(items.iter().map(constant).collect::<Result<Vec<_>>>()?),
        Value::Object(_) => return Err(wrong("An object cannot be used as a value.")),
    })
}

/// People who did something in a time, or did it so many times.
fn performed(property: &Property, key: &str, scope: Scope, rules: &Rules) -> Result<Expr> {
    let person = match scope {
        Scope::Event => "person_id",
        Scope::Person => "id",
        _ => return Err(wrong("Filters on what people did need events or persons.")),
    };
    let counts = match text(&property.value).as_str() {
        "performed_event" => false,
        "performed_event_multiple" => true,
        other => {
            let message = format!("A filter cannot find people by `{other}`.");
            return Err(wrong(message).suggest("Use a cohort."));
        }
    };
    let more = &property.behavior;
    let positive = |value: &Value| text(value).parse::<u32>().ok().filter(|n| *n > 0);
    let mut all = vec![match more.event_type.as_deref() {
        Some("actions") => {
            let action = rules
                .actions
                .iter()
                .find(|action| action.id.to_string() == key);
            let action = action
                .ok_or_else(|| wrong(format!("The action `{key}` of a filter does not exist.")))?;
            crate::actions::steps(&crate::actions::read(action), rules)?
        }
        _ => eq(field(["event"]), key),
    }];
    let time = || field(["timestamp"]);
    let date = |text: &str| {
        let time = rules.clock.parse(text).map(|(time, _)| time);
        time.ok_or_else(|| wrong(format!("`{text}` is not a date.")))
    };
    let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    let from = match (given(&more.explicit_datetime), &more.time_interval) {
        (Some(text), _) => date(&text)?,
        (None, Some(unit)) => {
            let letter = match unit.as_str() {
                "day" => "d",
                "week" => "w",
                "month" => "m",
                "year" => "y",
                other => return Err(wrong(format!("There is no time interval `{other}`."))),
            };
            let count = positive(&more.time_value)
                .ok_or_else(|| wrong("The number of days or weeks of a filter is not valid."))?;
            date(&format!("-{count}{letter}"))?
        }
        // Everything ever would read all events.
        _ => return Err(wrong("Filters on what people did need a time.")),
    };
    all.push(compare(CompareOp::Gt, time(), from));
    if let Some(to) = given(&more.explicit_datetime_to) {
        all.push(compare(CompareOp::Lt, time(), date(&to)?));
    }
    if !is_empty(&more.event_filters) {
        all.push(properties(&more.event_filters, Scope::Event, rules)?);
    }
    let mut people = select([field(["person_id"])])
        .from("events")
        .filter(and(all))
        .group_by([field(["person_id"])]);
    if counts {
        let count = positive(&more.operator_value)
            .ok_or_else(|| wrong("The number of times of a filter is not valid."))?;
        let op = match property.operator.as_deref().unwrap_or("exact") {
            "gte" => CompareOp::GtEq,
            "lte" => CompareOp::LtEq,
            "gt" => CompareOp::Gt,
            "lt" => CompareOp::Lt,
            "eq" | "exact" => CompareOp::Eq,
            other => return Err(wrong(format!("Times cannot be compared with `{other}`."))),
        };
        people = people.having(compare(op, call("count", []), count));
    }
    let op = match is_yes(&property.negation) {
        true => CompareOp::NotIn,
        false => CompareOp::In,
    };
    Ok(compare(op, field([person]), people.build()))
}

/// A filter in `{filters(...)}`: its operator and value for the expression that the query
/// gives for its key. The type does not matter, as in PostHog, except for those that are
/// about more than one value.
fn single_bound(
    property: &Property,
    pairs: &[[Expr; 2]],
    whose: &str,
    rules: &Rules,
) -> Result<Expr> {
    let kind = property.kind.as_deref().unwrap_or("event");
    let operator = property.operator.as_deref().unwrap_or("exact");
    if kind != "behavioral" && !is_complete(property, kind, operator) {
        return Ok(true.into());
    }
    let what = match kind {
        "hogql" => Some("SQL"),
        "cohort" | "static-cohort" | "dynamic-cohort" | "precalculated-cohort" => Some("a cohort"),
        "element" => Some("an element"),
        "recording" => Some("a recording"),
        "behavioral" => Some("what people did"),
        _ => None,
    };
    if let Some(what) = what {
        let message = format!("{whose} by {what} does not work with `{{filters(...)}}`.");
        return Err(wrong(message).suggest("Remove it, or use `{filters}` on `events`."));
    }
    let key = text(&property.key);
    let Some(target) = bound_to(pairs, &key) else {
        let message = format!("{whose} on `{key}` has no column in `{{filters(...)}}`.");
        let instead = format!("Add `my_column AS '{key}'`, or `null AS '{key}'` to ignore it.");
        return Err(wrong(message).suggest(instead));
    };
    if is_null(target) {
        return Ok(true.into());
    }
    let groups = ["$group_0", "$group_1", "$group_2", "$group_3", "$group_4"];
    let value: Value = match (&property.value, groups.contains(&key.as_str())) {
        // Keys of groups are texts, whatever the filter has.
        (Value::Array(list), true) => list.iter().map(text).collect(),
        (one, true) => text(one).into(),
        (value, false) => value.clone(),
    };
    condition(target, operator, &value, rules)
}

fn single(property: &Property, scope: Scope, rules: &Rules) -> Result<Expr> {
    let kind = property.kind.as_deref().unwrap_or("event");
    let operator = property.operator.as_deref().unwrap_or("exact");
    let key = match &property.key {
        Value::Null => String::new(),
        key => text(key),
    };
    let value = &property.value;
    if kind == "behavioral" {
        return performed(property, &key, scope, rules);
    }
    if !is_complete(property, kind, operator) {
        return Ok(true.into());
    }
    let misplaced = || {
        let place = match scope {
            Scope::Event => "events",
            Scope::Person => "persons",
            Scope::Group => "groups",
            Scope::Session => "sessions",
        };
        wrong(format!(
            "A filter of type `{kind}` does not work on {place}."
        ))
    };
    match kind {
        "hogql" => return written(&key),
        "cohort" | "static-cohort" | "dynamic-cohort" | "precalculated-cohort" => {
            let person = match scope {
                Scope::Event => "person_id",
                Scope::Person => "id",
                _ => return Err(misplaced()),
            };
            // Old filters have it as text, or as `5.0`.
            let id = text(value).trim().parse::<f64>().ok();
            let id = id.filter(|id| id.fract() == 0.0 && id.abs() < 1e15);
            let id = id
                .ok_or_else(|| wrong("The value of a cohort filter must be the id of a cohort."))?
                as i64;
            let negated = is_yes(&property.negation) || operator == "not_in";
            let op = match negated {
                true => CompareOp::NotInCohort,
                false => CompareOp::InCohort,
            };
            return Ok(compare(op, field([person]), id));
        }
        "element" if scope == Scope::Event => return element(&key, operator, value, rules),
        "element" => return Err(misplaced()),
        _ => {}
    }
    if key.is_empty() {
        return Err(wrong("A property filter has no key."));
    }
    let group = property.group_type_index.unwrap_or(0);
    let target = match (kind, scope) {
        ("event" | "feature", Scope::Event) if key == "$elements_chain" => {
            field(["elements_chain"])
        }
        ("event", Scope::Event) if EXCEPTION_LISTS.contains(&key.as_str()) => {
            return exception_list(field(["properties", &key]), operator, value, rules);
        }
        ("event" | "feature", Scope::Event) => field(["properties", &key]),
        ("event_metadata", Scope::Event) => field([key.as_str()]),
        ("event_metadata", Scope::Group) => {
            let index = key
                .strip_prefix("$group_")
                .and_then(|n| n.parse::<i64>().ok());
            let index = index.filter(|n| (0..5).contains(n)).ok_or_else(misplaced)?;
            if value.as_array().is_some_and(|list| list.len() > 1) {
                return Err(wrong(format!(
                    "A filter on `{key}` can only have one value."
                )));
            }
            let key = condition(&field(["key"]), operator, value, rules)?;
            return Ok(and([key, eq(field(["index"]), index)]));
        }
        ("person", Scope::Event) if key == "distinct_id" => field(["distinct_id"]),
        ("person", Scope::Event) => field(["person", "properties", &key]),
        ("person", Scope::Person) if key == "distinct_id" => {
            return with_distinct_id(operator, value, rules);
        }
        ("person", Scope::Person) => field(["properties", &key]),
        ("person_metadata", _) if key != "created_at" => {
            return Err(wrong(format!("Persons have no `{key}` to filter on.")));
        }
        ("person_metadata", Scope::Event) => field(["person", &key]),
        ("person_metadata", Scope::Person) => field([key.as_str()]),
        ("group", Scope::Event) if key == "$group_key" => field([format!("$group_{group}")]),
        ("group", Scope::Event) => field([&format!("group_{group}"), "properties", &key]),
        ("group", Scope::Group) if key == "$group_key" => field(["key"]),
        ("group", Scope::Group) => field(["properties", &key]),
        ("session", Scope::Event) => field(["session", &key]),
        ("session", Scope::Session) => field([key.as_str()]),
        (
            "event" | "feature" | "event_metadata" | "person" | "person_metadata" | "group"
            | "session",
            _,
        ) => return Err(misplaced()),
        _ => {
            return Err(wrong(format!(
                "Filters of type `{kind}` are not supported."
            )));
        }
    };
    condition(&target, operator, value, rules)
}

/// The operator without its `not`.
fn positive(operator: &str) -> &str {
    match operator {
        "is_not" => "exact",
        "is_not_set" => "is_set",
        "semver_neq" => "semver_eq",
        "is_cleaned_path_not_exact" => "is_cleaned_path_exact",
        other => other.strip_prefix("not_").unwrap_or(other),
    }
}

/// Persons do not have their distinct ids. Events do, so a person without events is
/// not found by them.
fn with_distinct_id(operator: &str, value: &Value, rules: &Rules) -> Result<Expr> {
    let found = condition(&field(["distinct_id"]), positive(operator), value, rules)?;
    let persons = select([field(["person_id"])]).from("events").filter(found);
    let op = match is_negative(operator) || operator == "is_not_set" {
        true => CompareOp::NotIn,
        false => CompareOp::In,
    };
    Ok(compare(op, field(["id"]), persons.build()))
}

/// The filter is about the elements of the list. A negative one is true if no element
/// matches, so also for a missing list.
fn exception_list(list: Expr, operator: &str, value: &Value, rules: &Rules) -> Result<Expr> {
    let list = call(
        "JSONExtract",
        [call("ifNull", [list, "".into()]), "Array(String)".into()],
    );
    if value.as_array().is_some_and(Vec::is_empty) {
        return Ok(true.into());
    }
    match operator {
        "is_set" => return Ok(call("notEmpty", [list])),
        "is_not_set" => return Ok(call("empty", [list])),
        _ => {}
    }
    let one = condition(&field(["v"]), positive(operator), value, rules)?;
    let any = call("arrayExists", [lambda(["v"], one), list]);
    Ok(match is_negative(operator) {
        true => not(any),
        false => any,
    })
}

/// HogQL that someone wrote as a filter.
fn written(text: &str) -> Result<Expr> {
    let placed = |error: Error| Error {
        message: format!("In the filter `{text}`: {}", error.message),
        span: Span::default(),
        suggestion: error.suggestion,
    };
    let mut expr = parse_expr(text).map_err(placed)?;
    expr.visit_mut(&mut |expr| {
        // `{filters}` in a filter would be the filter itself. With arguments it is a call.
        let placeholder = match &expr.kind {
            ExprKind::Placeholder(_) => true,
            ExprKind::Call(call) => call.name.starts_with('{'),
            _ => false,
        };
        if placeholder {
            let error = Error::new("A filter cannot have placeholders.", expr.span);
            return Err(placed(error));
        }
        Ok(())
    })?;
    unplaced(expr)
}

/// Without positions, for text that is only a part of what the person sees.
pub(crate) fn unplaced(mut expr: Expr) -> Result<Expr> {
    expr.visit_mut(&mut |expr| {
        expr.span = Span::default();
        Ok(())
    })?;
    Ok(expr)
}

pub(crate) fn element(key: &str, operator: &str, value: &Value, rules: &Rules) -> Result<Expr> {
    match key {
        "href" => condition(&field(["elements_chain_href"]), operator, value, rules),
        "text" | "$el_text" => {
            let texts = field(["elements_chain_texts"]);
            // "Not this text" is about all texts of the element.
            let one = condition(&field(["text"]), positive(operator), value, rules)?;
            let any = call("arrayExists", [lambda(["text"], one), texts]);
            Ok(match is_negative(operator) {
                true => not(any),
                false => any,
            })
        }
        "tag_name" => {
            let tags = match value {
                Value::Array(tags) => tags.iter().map(text).collect(),
                tag => vec![text(tag)],
            };
            let tags = tags.iter().map(|tag| escape_regex(tag)).collect::<Vec<_>>();
            let pattern = format!(r"(^|;)({})(\.|$|;|:)", tags.join("|"));
            let op = match operator {
                "exact" => CompareOp::Regex,
                "is_not" => CompareOp::NotRegex,
                _ => {
                    return Err(wrong(
                        "A tag can only be compared with `exact` or `is_not`.",
                    ));
                }
            };
            Ok(compare(op, field(["elements_chain"]), pattern))
        }
        "selector" => {
            let one = |selector: &Value| {
                let patterns = selector::patterns(&text(selector)).map_err(wrong)?;
                let chain = |pattern| compare(CompareOp::Regex, field(["elements_chain"]), pattern);
                Ok(or(patterns.into_iter().map(chain)))
            };
            let found = match value {
                Value::Array(list) => or(list.iter().map(one).collect::<Result<Vec<_>>>()?),
                selector => one(selector)?,
            };
            match operator {
                "exact" => Ok(found),
                "is_not" => Ok(not(found)),
                _ => Err(wrong(
                    "A selector can only be compared with `exact` or `is_not`.",
                )),
            }
        }
        _ => Err(wrong(format!("Elements have no `{key}`."))
            .suggest("Filter on `text`, `href`, `tag_name` or `selector`.")),
    }
}

pub(crate) fn escape_regex(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if !c.is_alphanumeric() && c != '_' && c.is_ascii() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether `target` meets one filter. An empty list of values is no filter.
fn condition(target: &Expr, operator: &str, value: &Value, rules: &Rules) -> Result<Expr> {
    match operator {
        "is_set" => return Ok(compare(CompareOp::NotEq, target.clone(), null())),
        "is_not_set" => return Ok(compare(CompareOp::Eq, target.clone(), null())),
        "between" | "not_between" => return between(target, operator, value),
        _ => {}
    }
    let list = match value {
        Value::Array(list) => list.as_slice(),
        one => std::slice::from_ref(one),
    };
    if matches!(value, Value::Array(_)) && list.is_empty() {
        return Ok(true.into());
    }
    let negative = is_negative(operator);
    let contains = operator.trim_start_matches("not_");
    if contains == "icontains_multi" || (contains == "icontains" && list.len() > 1) {
        return Ok(contains_any(target, list, negative));
    }
    if let "exact" | "is_not" | "in" | "not_in" = operator {
        if let [only] = list {
            let op = match negative {
                true => CompareOp::NotEq,
                false => CompareOp::Eq,
            };
            return Ok(compare(op, target.clone(), constant(only)?));
        }
        // NULL cannot be in a list.
        let missing = list.iter().any(Value::is_null);
        let known = list.iter().filter(|value| !value.is_null());
        let known = tuple(known.map(constant).collect::<Result<Vec<_>>>()?);
        let op = match negative {
            true => CompareOp::NotIn,
            false => CompareOp::In,
        };
        let found = compare(op, target.clone(), known);
        return Ok(match (missing, negative) {
            (false, _) => found,
            (true, false) => or([found, compare(CompareOp::Eq, target.clone(), null())]),
            (true, true) => and([found, compare(CompareOp::NotEq, target.clone(), null())]),
        });
    }
    let each = list.iter().map(|value| one(target, operator, value, rules));
    let each = each.collect::<Result<Vec<_>>>()?;
    Ok(match negative {
        true => and(each),
        false => or(each),
    })
}

/// Several texts are searched as they are. Only a single one can have the wildcards
/// `%` and `_`.
fn contains_any(target: &Expr, list: &[Value], negative: bool) -> Expr {
    // ClickHouse takes at most 255 at once.
    let found = list.chunks(255).map(|part| {
        let texts = array(part.iter().map(|value| text(value).into()));
        let found = call(
            "multiSearchAnyCaseInsensitive",
            [call("toString", [target.clone()]), texts],
        );
        call("ifNull", [found, false.into()])
    });
    match negative {
        true => not(or(found)),
        false => or(found),
    }
}

/// The path with the team's replacements, such as `/user/<id>`.
pub(crate) fn cleaned(path: Expr, rules: &Rules) -> Expr {
    let text = call("toString", [path]);
    rules.path_cleaning.iter().fold(text, |path, (from, to)| {
        call(
            "replaceRegexpAll",
            [path, from.as_str().into(), to.as_str().into()],
        )
    })
}

fn one(target: &Expr, operator: &str, value: &Value, rules: &Rules) -> Result<Expr> {
    let like = |op, pattern: String| Ok(compare(op, target.clone(), pattern));
    let text = text(value);
    match operator {
        "is_cleaned_path_exact" | "is_cleaned_path_not_exact" => {
            let op = match is_negative(operator) {
                true => CompareOp::NotEq,
                false => CompareOp::Eq,
            };
            let wanted = cleaned(text.into(), rules);
            Ok(compare(op, cleaned(target.clone(), rules), wanted))
        }
        "icontains" => like(CompareOp::ILike, format!("%{text}%")),
        "not_icontains" => like(CompareOp::NotILike, format!("%{text}%")),
        "starts_with" => like(CompareOp::ILike, format!("{text}%")),
        "not_starts_with" => like(CompareOp::NotILike, format!("{text}%")),
        "ends_with" => like(CompareOp::ILike, format!("%{text}")),
        "not_ends_with" => like(CompareOp::NotILike, format!("%{text}")),
        "regex" => like(CompareOp::Regex, text),
        "not_regex" => like(CompareOp::NotRegex, text),
        "gt" | "gte" | "min" | "lt" | "lte" | "max" => {
            let op = match operator {
                "gt" => CompareOp::Gt,
                "gte" | "min" => CompareOp::GtEq,
                "lt" => CompareOp::Lt,
                _ => CompareOp::LtEq,
            };
            // The web app sends numbers as text.
            let bound = match number(value) {
                Some(number) => number.into(),
                None => constant(value)?,
            };
            Ok(compare(op, target.clone(), bound))
        }
        "is_date_exact" | "is_date_before" | "is_date_after" => {
            let op = match operator {
                "is_date_exact" => CompareOp::Eq,
                "is_date_before" => CompareOp::Lt,
                _ => CompareOp::Gt,
            };
            let time: Option<DateTime<Utc>> = rules.clock.parse(&text).map(|(time, _)| time);
            let time = time.ok_or_else(|| wrong(format!("`{text}` is not a date.")))?;
            // Text is read as a time in the time zone of the team.
            let target = call("toDateTime64", [target.clone(), 6.into()]);
            Ok(compare(op, target, time))
        }
        _ => match operator.strip_prefix("semver_") {
            Some(operator) => semver(target, operator, &text),
            None => Err(wrong(format!("There is no operator `{operator}`."))),
        },
    }
}

fn number(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.as_f64(),
        // Stored numbers above 1e308 come as text. No property is as large, so the largest
        // number that there is gives the same answers.
        Value::String(text) if text.trim().ends_with(|c: char| c.is_ascii_digit()) => {
            let number = text.trim().parse::<f64>().ok();
            number.map(|number| number.clamp(f64::MIN, f64::MAX))
        }
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    };
    number.filter(|number| number.is_finite())
}

fn between(target: &Expr, operator: &str, value: &Value) -> Result<Expr> {
    let bounds = value.as_array().map(Vec::as_slice);
    let bounds = match bounds {
        Some([low, high]) => number(low).zip(number(high)),
        _ => None,
    };
    let Some((low, high)) = bounds.filter(|(low, high)| low <= high) else {
        return Err(wrong(format!(
            "`{operator}` needs two numbers, the smaller one first."
        )));
    };
    let (low, high) = (Box::new(low.into()), Box::new(high.into()));
    let expr = Box::new(target.clone());
    let negated = operator == "not_between";
    let within: Expr = ExprKind::Between {
        expr,
        low,
        high,
        negated,
    }
    .into();
    // A missing value, or one that is no number, is in no range.
    Ok(match negated {
        true => {
            let number = call("toFloat", [target.clone()]);
            or([within, compare(CompareOp::Eq, number, null())])
        }
        false => within,
    })
}

const VERSION: &str = r"^\s*v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:[-+][^\s]*)?\s*$";

fn semver(target: &Expr, operator: &str, text: &str) -> Result<Expr> {
    let bad = || wrong(format!("`{text}` is not a version.")).suggest("Write it as `1.2.3`.");
    let sortable = |value: Expr| call("sortableSemver", [value]);
    let valid = compare(CompareOp::Regex, target.clone(), VERSION);
    let check =
        |op, version: String| compare(op, sortable(target.clone()), sortable(version.into()));
    let op = match operator {
        "eq" => Some(CompareOp::Eq),
        "neq" => Some(CompareOp::NotEq),
        "gt" => Some(CompareOp::Gt),
        "gte" => Some(CompareOp::GtEq),
        "lt" => Some(CompareOp::Lt),
        "lte" => Some(CompareOp::LtEq),
        _ => None,
    };
    if let Some(op) = op {
        return Ok(and([valid, check(op, text.to_owned())]));
    }
    let base = text
        .trim()
        .trim_start_matches('v')
        .split('-')
        .next()
        .unwrap_or_default();
    let base = match operator {
        "wildcard" => base.trim_end_matches(['.', '*']),
        _ => base,
    };
    let parts = base.split('.').map(|part| part.parse::<u32>().ok());
    let parts: Vec<u32> = parts.collect::<Option<_>>().ok_or_else(bad)?;
    let part = |index: usize| parts.get(index).copied().unwrap_or(0);
    let (major, minor, patch) = (part(0), part(1), part(2));
    let next = |number: u32| number.saturating_add(1);
    let below = match (operator, parts.len()) {
        ("tilde" | "wildcard", 1) => (next(major), 0, 0),
        ("tilde", _) | ("wildcard", 2) => (major, next(minor), 0),
        ("wildcard", _) => (major, minor, next(patch)),
        ("caret", _) if major > 0 => (next(major), 0, 0),
        ("caret", _) if minor > 0 => (0, next(minor), 0),
        ("caret", _) => (0, 0, next(patch)),
        _ => return Err(wrong(format!("There is no operator `semver_{operator}`."))),
    };
    let version = |(a, b, c)| format!("{a}.{b}.{c}");
    Ok(and([
        valid,
        check(CompareOp::GtEq, version((major, minor, patch))),
        check(CompareOp::Lt, version(below)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules() -> Rules<'static> {
        Rules {
            clock: Clock {
                now: DateTime::UNIX_EPOCH + chrono::Duration::seconds(1_715_772_600),
                timezone: chrono_tz::Tz::UTC,
                week_starts_monday: false,
            },
            path_cleaning: &[],
            person_names: &[],
            actions: &[],
        }
    }

    fn check(filter: &Value, expected: &str) {
        let found = match properties(filter, Scope::Event, &rules()) {
            Ok(expr) => expr.to_string(),
            Err(error) => error.describe(""),
        };
        assert_eq!(found, expected, "{filter}");
    }

    /// `{filters(...)}` with names for the columns of the query itself.
    #[test]
    fn filters_on_named_columns() {
        let day = |day: i64| DateTime::UNIX_EPOCH + chrono::Duration::days(day);
        let dates = DateRange {
            from: Some(day(1)),
            to: Some(day(3)),
            to_inclusive: true,
        };
        let check = |placeholder: &str, dates: &DateRange, filters: &Filters, expected: &str| {
            let ExprKind::Call(call) = parse_expr(placeholder).unwrap().kind else {
                panic!("{placeholder}")
            };
            let (pairs, _) = call.args.as_chunks::<2>();
            let found = match filters.bound(dates, pairs, &rules()) {
                Ok(expr) => expr.to_string(),
                Err(error) => error.describe(""),
            };
            assert_eq!(found, expected, "{placeholder} {filters:?}");
        };
        let given = |properties: Value| Filters {
            properties,
            ..Filters::default()
        };
        let none = given(json!(null));
        let always = DateRange::default();
        let range = "(joined >= toDateTime('1970-01-02T00:00:00.000000Z')) AND (joined <= toDateTime('1970-01-04T00:00:00.000000Z'))";
        check("{filters(joined AS timestamp)}", &dates, &none, range);
        check("{filters(joined AS timestamp)}", &always, &none, "true");
        check("{filters(null AS timestamp)}", &dates, &none, "true");
        check("{filters(tier AS plan)}", &always, &none, "true");
        check(
            "{filters(tier AS plan)}",
            &dates,
            &none,
            "A date range is set, but `{filters(...)}` has no column for it. Add `my_column AS timestamp`, or `null AS timestamp` to ignore the dates.",
        );
        let both = "{filters(joined AS timestamp, lower(tier) AS 'plan', org AS '$group_0', null AS city)}";
        let plan = |operator: &str, value: Value| json!({"key": "plan", "operator": operator, "value": value});
        for (properties, expected) in [
            (json!([plan("exact", json!("a"))]), "lower(tier) = 'a'"),
            (
                json!([plan("is_not", json!(["a", "b"]))]),
                "lower(tier) NOT IN ('a', 'b')",
            ),
            (json!([plan("is_set", json!(null))]), "lower(tier) != NULL"),
            // The type of the filter does not matter.
            (
                json!([{"key": "plan", "type": "person", "operator": "icontains", "value": "a"}]),
                "lower(tier) ILIKE '%a%'",
            ),
            (
                json!([{"key": "$group_0", "type": "event_metadata", "value": [123, 4.0]}]),
                "org IN ('123', '4')",
            ),
            (
                json!({"type": "OR", "values": [plan("exact", json!("a")), plan("gt", json!(5))]}),
                "(lower(tier) = 'a') OR (lower(tier) > 5.0)",
            ),
            // Left out by the query, and not finished by the person.
            (json!([{"key": "city", "value": "a"}]), "true"),
            (json!([{"key": "country"}]), "true"),
            (
                json!([{"key": "country", "value": "a"}]),
                "The filter on `country` has no column in `{filters(...)}`. Add `my_column AS 'country'`, or `null AS 'country'` to ignore it.",
            ),
            (
                json!([{"key": "id", "type": "cohort", "value": 5}]),
                "The filter by a cohort does not work with `{filters(...)}`. Remove it, or use `{filters}` on `events`.",
            ),
            (
                json!([{"key": "plan = 'a'", "type": "hogql"}]),
                "The filter by SQL does not work with `{filters(...)}`. Remove it, or use `{filters}` on `events`.",
            ),
            (
                json!([{"key": "selector", "type": "element", "value": ".a"}]),
                "The filter by an element does not work with `{filters(...)}`. Remove it, or use `{filters}` on `events`.",
            ),
        ] {
            check(both, &always, &given(properties), expected);
        }
        let tests = Filters {
            test_accounts: json!([{"key": "email", "type": "person", "operator": "not_icontains", "value": "@example.com"}]),
            ..Filters::default()
        };
        check(
            "{filters(mail AS email)}",
            &always,
            &tests,
            "mail NOT ILIKE '%@example.com%'",
        );
        check(
            both,
            &always,
            &tests,
            "The filter for test accounts on `email` has no column in `{filters(...)}`. Add `my_column AS 'email'`, or `null AS 'email'` to ignore it.",
        );
    }

    #[test]
    fn filters_as_hogql() {
        let event = |operator: &str, value: Value| json!({"key": "a", "operator": operator, "value": value});
        for (filter, expected) in [
            (json!([]), "true"),
            (json!(null), "true"),
            (json!({"type": "OR", "values": []}), "true"),
            (json!([{"key": "a", "value": "b"}]), "properties.a = 'b'"),
            (event("exact", json!([])), "true"),
            (event("exact", json!(["b"])), "properties.a = 'b'"),
            (event("exact", json!(["b", 2])), "properties.a IN ('b', 2)"),
            (
                event("is_not", json!(["b", null])),
                "(properties.a NOT IN ('b',)) AND (properties.a != NULL)",
            ),
            (
                event("icontains", json!(["b", "c"])),
                "ifNull(multiSearchAnyCaseInsensitive(toString(properties.a), ['b', 'c']), false)",
            ),
            (
                event("not_icontains", json!(["b", "c"])),
                "not(ifNull(multiSearchAnyCaseInsensitive(toString(properties.a), ['b', 'c']), false))",
            ),
            (
                event("icontains", json!(["b_"])),
                "properties.a ILIKE '%b_%'",
            ),
            // Saved before they were complete.
            (json!({"key": "a", "type": "event"}), "true"),
            (json!({"value": "a"}), "true"),
            (json!({"type": "empty"}), "true"),
            (json!({"type": "group", "key": "a", "value": "b"}), "true"),
            (json!({"type": "flag", "key": "a", "value": true}), "true"),
            (
                json!({"key": "a", "operator": "is_set"}),
                "properties.a != NULL",
            ),
            (
                json!({"type": "behavioral", "key": "$pageview", "value": "performed_event"}),
                "Filters on what people did need a time.",
            ),
            (
                json!({"type": "behavioral", "key": "a", "value": "stopped_performing_event"}),
                "A filter cannot find people by `stopped_performing_event`. Use a cohort.",
            ),
            (
                json!({"type": "behavioral", "key": "7", "event_type": "actions", "value": "performed_event",
                    "time_value": 1, "time_interval": "day"}),
                "The action `7` of a filter does not exist.",
            ),
            (
                json!({"type": "behavioral", "key": "a", "value": "performed_event_multiple", "operator": "gte",
                    "operator_value": 0, "time_value": "1", "time_interval": "day"}),
                "The number of times of a filter is not valid.",
            ),
            (
                json!({"type": "behavioral", "key": "a", "value": "performed_event_multiple", "operator": "gte",
                    "operator_value": 2, "time_value": "1", "time_interval": "day", "negation": true,
                    "event_filters": [{"key": "b", "value": "c", "type": "event"}]}),
                "person_id NOT IN (SELECT person_id FROM events WHERE (event = 'a') AND (timestamp > toDateTime('2024-05-14T11:30:00.000000Z')) AND (properties.b = 'c') GROUP BY person_id HAVING count() >= 2)",
            ),
            (
                json!({"type": "hogql", "key": "event = 'a' and {filters}"}),
                "In the filter `event = 'a' and {filters}`: A filter cannot have placeholders.",
            ),
            (
                json!({"type": "hogql", "key": "{filters(timestamp AS timestamp)}"}),
                "In the filter `{filters(timestamp AS timestamp)}`: A filter cannot have placeholders.",
            ),
            (event("gt", json!("5")), "properties.a > 5.0"),
            (
                event("is_date_after", json!("-1d")),
                "toDateTime64(properties.a, 6) > toDateTime('2024-05-14T11:30:00.000000Z')",
            ),
            (
                event("between", json!([1, "2"])),
                "properties.a BETWEEN 1.0 AND 2.0",
            ),
            (
                event("between", json!([3, 2])),
                "`between` needs two numbers, the smaller one first.",
            ),
            (
                event("semver_tilde", json!("1.2")),
                &format!(
                    "(properties.a =~ '{}') AND (sortableSemver(properties.a) >= sortableSemver('1.2.0')) AND (sortableSemver(properties.a) < sortableSemver('1.3.0'))",
                    VERSION.replace('\\', "\\\\")
                ),
            ),
            (
                event("nonsense", json!(1)),
                "There is no operator `nonsense`.",
            ),
            (
                json!({"type": "OR", "values": [
                    {"type": "AND", "values": [{"key": "a", "value": 1, "type": "person"}]},
                    {"key": "id", "type": "cohort", "value": 7, "negation": true},
                ]}),
                "(person.properties.a = 1) OR (person_id NOT IN COHORT 7)",
            ),
            (
                json!({"type": "group", "key": "$group_key", "group_type_index": 2, "value": "x"}),
                "$group_2 = 'x'",
            ),
            (
                json!({"type": "dynamic-cohort", "key": "id", "value": " 5.0 ", "operator": "exact", "negation": "false"}),
                "person_id IN COHORT 5",
            ),
            (
                json!({"type": "cohort", "key": "id", "value": 5.0, "negation": "true"}),
                "person_id NOT IN COHORT 5",
            ),
            (
                json!({"type": "cohort", "key": "id", "value": 5, "operator": "not_in"}),
                "person_id NOT IN COHORT 5",
            ),
            (
                json!({"type": "person", "key": "a", "operator": "not_in", "value": ["x"]}),
                "person.properties.a != 'x'",
            ),
            (
                event("gt", json!([1, 2])),
                "(properties.a > 1.0) OR (properties.a > 2.0)",
            ),
            (
                json!({"type": "session", "key": "$session_duration", "operator": "gt", "value": 3}),
                "session.$session_duration > 3.0",
            ),
            (
                json!({"type": "hogql", "key": "event = 'a' or 1"}),
                "(event = 'a') OR 1",
            ),
            (
                json!({"type": "element", "key": "tag_name", "value": "a.b"}),
                r"elements_chain =~ '(^|;)(a\\.b)(\\.|$|;|:)'",
            ),
            (
                json!({"type": "element", "key": "text", "operator": "is_not", "value": "Buy"}),
                "not(arrayExists((text) -> text = 'Buy', elements_chain_texts))",
            ),
            (
                json!({"type": "element", "key": "selector", "value": "a:hover"}),
                "Cannot read the selector at `:hover`.",
            ),
            (
                json!({"type": "recording", "key": "x", "value": "a"}),
                "Filters of type `recording` are not supported.",
            ),
            (
                json!({"type": "hogql", "key": "event ="}),
                "In the filter `event =`: ",
            ),
        ] {
            if let Some(start) = expected.strip_suffix("`: ") {
                let Err(error) = properties(&filter, Scope::Event, &rules()) else {
                    panic!("{filter}")
                };
                assert!(error.message.starts_with(start), "{error}");
                continue;
            }
            check(&filter, expected);
        }
    }
}
