//! The criteria of a dynamic cohort, read from PostHog's stored format:
//! `{"properties": {"type": "OR", "values": [{"type": "AND", "values": [...]}]}}`.

use serde_json::{Map, Value};

/// As deep as the flags server goes.
const MAX_DEPTH: usize = 60;
const MAX_CRITERIA: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    All(Vec<Node>),
    Any(Vec<Node>),
    One { what: Criterion, negated: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Criterion {
    /// A property filter on persons.
    Person(Value),
    Cohort(i64),
    Behaviour(Box<Behaviour>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Behaviour {
    pub kind: Kind,
    pub event: Subject,
    /// Property filters on `event`.
    pub filters: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Did(Window),
    Times(Window, Count),
    /// The first one ever is in the window.
    First(Window),
    /// The other event comes within `within` after it.
    Sequence {
        window: Window,
        then: Subject,
        within: Span,
    },
    /// In at least `at_least` of the last `periods`, each `length` long.
    Regularly {
        count: Count,
        length: Span,
        periods: u32,
        at_least: u32,
    },
    /// Did it in `window`, but not in the last `recent`.
    Stopped {
        window: Span,
        recent: Span,
    },
    /// Did it before `window` and in the last `recent`, but not between.
    Restarted {
        window: Span,
        recent: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Subject {
    Event(String),
    Action(i64),
}

/// Dates as filters write them, such as `-30d`.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub from: String,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub number: u32,
    pub unit: Unit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Count {
    pub compare: Compare,
    pub number: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Compare {
    Exactly,
    AtLeast,
    AtMost,
    More,
    Less,
}

impl Span {
    pub fn seconds(self) -> i64 {
        let unit = match self.unit {
            Unit::Minute => 60,
            Unit::Hour => 3_600,
            Unit::Day => 86_400,
            Unit::Week => 604_800,
            Unit::Month => 2_592_000,
            Unit::Year => 31_536_000,
        };
        i64::from(self.number) * unit
    }

    /// `count` times as long ago, as a date of a filter.
    pub fn ago(self, count: u32) -> String {
        let unit = match self.unit {
            Unit::Minute => 'M',
            Unit::Hour => 'h',
            Unit::Day => 'd',
            Unit::Week => 'w',
            Unit::Month => 'm',
            Unit::Year => 'y',
        };
        format!("-{}{unit}", self.number.saturating_mul(count))
    }
}

pub struct Criteria {
    pub root: Node,
    /// The team's filters for its own people count too.
    pub filter_test_accounts: bool,
}

pub fn read(filters: &Value) -> Result<Criteria, String> {
    let mut left = MAX_CRITERIA;
    if filters.is_null() {
        return Err("The criteria are nested too deeply.".into());
    }
    let properties = &filters["properties"];
    if properties.is_null() {
        return Err("The cohort has no criteria.".into());
    }
    Ok(Criteria {
        root: node(properties, 0, &mut left)?,
        filter_test_accounts: filters["filterTestAccounts"] == true,
    })
}

fn node(value: &Value, depth: usize, left: &mut usize) -> Result<Node, String> {
    if depth > MAX_DEPTH {
        return Err("The criteria are nested too deeply.".into());
    }
    let Value::Object(map) = value else {
        return Err("Each criterion must be an object.".into());
    };
    let kind = text(map, "type").unwrap_or("person");
    if let Some(Value::Array(values)) = map.get("values") {
        if values.is_empty() {
            return Err("A group has no criteria.".into());
        }
        let values = values.iter().map(|value| node(value, depth + 1, left));
        let values = values.collect::<Result<_, _>>()?;
        return match kind {
            "AND" | "property" => Ok(Node::All(values)),
            "OR" => Ok(Node::Any(values)),
            _ => Err("A group of criteria must be AND or OR.".into()),
        };
    }
    *left = left
        .checked_sub(1)
        .ok_or("A cohort can have 500 criteria.")?;
    let mut negated = map.get("negation") == Some(&Value::Bool(true));
    let what = match kind {
        "person" | "person_metadata" => Criterion::Person(person(map, kind)?),
        "cohort" | "static-cohort" | "dynamic-cohort" | "precalculated-cohort" => {
            negated |= text(map, "operator") == Some("not_in");
            Criterion::Cohort(number(map.get("value")).ok_or("A cohort criterion has no id.")?)
        }
        "behavioral" => Criterion::Behaviour(Box::new(behaviour(map)?)),
        other => return Err(format!("Cohorts cannot have criteria of type `{other}`.")),
    };
    Ok(Node::One { what, negated })
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)?.as_str().filter(|text| !text.is_empty())
}

/// Some are stored as text.
fn number(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(number) => number.as_i64().or_else(|| {
            number
                .as_f64()
                .filter(|n| n.fract() == 0.0)
                .map(|n| n as i64)
        }),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn person(map: &Map<String, Value>, kind: &str) -> Result<Value, String> {
    let key = text(map, "key").ok_or("A property criterion has no property.")?;
    if kind == "person_metadata" && key != "created_at" {
        return Err(format!("Persons have no `{key}` to filter on."));
    }
    let operator = text(map, "operator").unwrap_or("exact");
    let value = map.get("value").unwrap_or(&Value::Null);
    if value.is_null() && !["is_set", "is_not_set"].contains(&operator) {
        return Err(format!("The criterion on `{key}` has no value."));
    }
    Ok(serde_json::json!({"type": kind, "key": key, "operator": operator, "value": value}))
}

fn behaviour(map: &Map<String, Value>) -> Result<Behaviour, String> {
    let positive = |key: &str, what: &str| {
        let number = number(map.get(key)).and_then(|number| u32::try_from(number).ok());
        let number = number.filter(|number| (1..=1_000_000).contains(number));
        number.ok_or_else(|| format!("{what} must be a whole number above 0."))
    };
    let span = |number: &str, unit: &str| {
        let unit = match text(map, unit) {
            Some("minute") => Unit::Minute,
            Some("hour") => Unit::Hour,
            Some("day") => Unit::Day,
            Some("week") => Unit::Week,
            Some("month") => Unit::Month,
            Some("year") => Unit::Year,
            _ => {
                return Err(
                    "A period must be in minutes, hours, days, weeks, months or years.".into(),
                );
            }
        };
        let number = positive(number, "The length of a period")?;
        Ok::<_, String>(Span { number, unit })
    };
    let subject = |key: &str, kind: &str| match text(map, kind) {
        None | Some("events") => match map.get(key).and_then(Value::as_str) {
            Some(name) if !name.is_empty() => Ok(Subject::Event(name.to_owned())),
            _ => Err("A criterion on events has no event.".to_owned()),
        },
        Some("actions") => number(map.get(key))
            .map(Subject::Action)
            .ok_or_else(|| "A criterion on actions has no action.".to_owned()),
        Some(_) => Err("A criterion is about `events` or `actions`.".to_owned()),
    };
    let window = || match text(map, "explicit_datetime") {
        Some(from) => Ok(Window {
            from: from.to_owned(),
            to: text(map, "explicit_datetime_to").map(str::to_owned),
        }),
        None => Ok::<_, String>(Window {
            from: span("time_value", "time_interval")?.ago(1),
            to: None,
        }),
    };
    let count = || {
        let compare = match text(map, "operator") {
            Some("gte") => Compare::AtLeast,
            Some("lte") => Compare::AtMost,
            Some("gt") => Compare::More,
            Some("lt") => Compare::Less,
            None | Some("eq" | "exact") => Compare::Exactly,
            Some(_) => return Err("The number of times has an unknown comparison.".to_owned()),
        };
        let number = positive("operator_value", "The number of times")?;
        Ok(Count { compare, number })
    };
    let both = || {
        let window = span("time_value", "time_interval")?;
        let recent = span("seq_time_value", "seq_time_interval")?;
        match recent.seconds() < window.seconds() {
            true => Ok((window, recent)),
            false => Err("The recent period must be shorter than the whole one.".to_owned()),
        }
    };
    let kind = match text(map, "value").unwrap_or_default() {
        "performed_event" => Kind::Did(window()?),
        "performed_event_multiple" | "performed_event_multiple_times" => {
            Kind::Times(window()?, count()?)
        }
        "performed_event_first_time" => Kind::First(window()?),
        "performed_event_sequence" => Kind::Sequence {
            window: window()?,
            then: subject("seq_event", "seq_event_type")?,
            within: span("seq_time_value", "seq_time_interval")?,
        },
        "performed_event_regularly" => {
            let periods = positive("total_periods", "The number of periods")?;
            let at_least = positive("min_periods", "The least number of periods")?;
            if at_least > periods || periods > 100 {
                return Err(
                    "There can be 100 periods, and not more must match than there are.".into(),
                );
            }
            let length = span("time_value", "time_interval")?;
            if length.seconds() < 86_400 {
                return Err("The periods must have at least a day.".into());
            }
            Kind::Regularly {
                count: count()?,
                length,
                periods,
                at_least,
            }
        }
        "stopped_performing_event" => {
            let (window, recent) = both()?;
            Kind::Stopped { window, recent }
        }
        "restarted_performing_event" => {
            let (window, recent) = both()?;
            Kind::Restarted { window, recent }
        }
        other => return Err(format!("Cohorts do not know the behaviour `{other}`.")),
    };
    Ok(Behaviour {
        kind,
        event: subject("key", "event_type")?,
        filters: map.get("event_filters").cloned().unwrap_or(Value::Null),
    })
}

impl Node {
    pub fn each(&self, see: &mut impl FnMut(&Criterion)) {
        match self {
            Self::All(nodes) | Self::Any(nodes) => nodes.iter().for_each(|node| node.each(see)),
            Self::One { what, .. } => see(what),
        }
    }

    pub fn cohorts(&self) -> Vec<i64> {
        let mut found = vec![];
        self.each(&mut |what| {
            if let Criterion::Cohort(id) = what {
                found.push(*id);
            }
        });
        found
    }

    pub fn actions(&self) -> Vec<i64> {
        let mut found = vec![];
        self.each(&mut |what| {
            let Criterion::Behaviour(behaviour) = what else {
                return;
            };
            let then = match &behaviour.kind {
                Kind::Sequence { then, .. } => Some(then),
                _ => None,
            };
            for subject in [Some(&behaviour.event), then].into_iter().flatten() {
                if let Subject::Action(id) = subject {
                    found.push(*id);
                }
            }
        });
        found
    }

    pub fn is_behavioural(&self) -> bool {
        let mut found = false;
        self.each(&mut |what| found |= matches!(what, Criterion::Behaviour(_)));
        found
    }
}

/// The filters as they are stored: without what PostHog's server computes for itself,
/// and with one value instead of a list of one where only one makes sense. The flags
/// server reads such a list as text.
pub fn clean(value: Value) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(clean).collect(),
        Value::Object(items) => {
            let computed = ["bytecode", "bytecode_error", "conditionHash"];
            let items = items
                .into_iter()
                .filter(|(key, _)| !computed.contains(&key.as_str()));
            // A value is not looked into.
            let items = items.map(|(key, item)| match key.as_str() {
                "value" => (key, item),
                _ => (key, clean(item)),
            });
            let mut items: Map<String, Value> = items.collect();
            let single = items
                .get("operator")
                .and_then(Value::as_str)
                .is_some_and(|operator| {
                    let texts = [
                        "contains",
                        "starts_with",
                        "ends_with",
                        "is_date_",
                        "semver_",
                    ];
                    texts.iter().any(|text| operator.contains(text))
                        && !operator.ends_with("_multi")
                });
            if let (true, Some(Value::Array(list))) = (single, items.get("value"))
                && let [Value::String(only)] = list.as_slice()
            {
                let only = Value::String(only.clone());
                items.insert("value".into(), only);
            }
            Value::Object(items)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn one(criterion: Value) -> Result<Node, String> {
        read(&json!({"properties": {"type": "AND", "values": [criterion]}})).map(|all| all.root)
    }

    #[test]
    fn reads_stored_forms() {
        let node = one(
            json!({"type": "behavioral", "key": "7", "event_type": "actions",
            "value": "performed_event_multiple", "operator": "gte", "operator_value": "3",
            "time_value": "30", "time_interval": "day", "negation": true}),
        );
        let behaviour = Behaviour {
            kind: Kind::Times(
                Window {
                    from: "-30d".into(),
                    to: None,
                },
                Count {
                    compare: Compare::AtLeast,
                    number: 3,
                },
            ),
            event: Subject::Action(7),
            filters: Value::Null,
        };
        let what = Criterion::Behaviour(Box::new(behaviour));
        assert_eq!(
            node,
            Ok(Node::All(vec![Node::One {
                what,
                negated: true
            }]))
        );
        let node = one(json!({"type": "cohort", "key": "id", "value": "5", "operator": "not_in"}));
        let what = Criterion::Cohort(5);
        assert_eq!(
            node,
            Ok(Node::All(vec![Node::One {
                what,
                negated: true
            }]))
        );
    }

    #[test]
    fn refuses_what_is_wrong() {
        let did = |change: Value| {
            let mut criterion = json!({"type": "behavioral", "key": "buy", "event_type": "events",
                "value": "performed_event", "time_value": 1, "time_interval": "day"});
            if let Some(all) = criterion.as_object_mut() {
                all.extend(change.as_object().cloned().unwrap_or_default());
            }
            criterion
        };
        assert!(one(did(json!({}))).is_ok());
        for wrong in [
            json!(5),
            json!({"type": "person", "key": "a"}),
            json!({"type": "person", "value": "a"}),
            json!({"type": "person_metadata", "key": "id", "value": 1}),
            json!({"type": "event", "key": "a", "value": 1}),
            json!({"type": "cohort", "value": "x"}),
            json!({"type": "AND", "values": []}),
            json!({"type": "XOR", "values": [{"type": "cohort", "value": 1}]}),
            did(json!({"key": ""})),
            did(json!({"event_type": "actions"})),
            did(json!({"time_value": 0})),
            did(json!({"time_interval": "century"})),
            did(json!({"value": "other"})),
            did(json!({"value": "performed_event_multiple", "operator_value": -1})),
            did(json!({"value": "performed_event_sequence"})),
            did(
                json!({"value": "stopped_performing_event", "seq_time_value": 2,
                "seq_time_interval": "day"}),
            ),
            did(
                json!({"value": "performed_event_regularly", "operator_value": 1,
                "min_periods": 3, "total_periods": 2}),
            ),
        ] {
            assert!(one(wrong.clone()).is_err(), "{wrong}");
        }
        assert!(read(&json!({})).is_err());
    }

    #[test]
    fn cleans() {
        let filters = json!({"properties": {"type": "AND", "values": [
            {"type": "person", "key": "a", "operator": "icontains", "value": ["x"], "bytecode": [1]},
            {"type": "person", "key": "a", "operator": "exact", "value": ["x"]}]}});
        let expected = json!({"properties": {"type": "AND", "values": [
            {"type": "person", "key": "a", "operator": "icontains", "value": "x"},
            {"type": "person", "key": "a", "operator": "exact", "value": ["x"]}]}});
        assert_eq!(clean(filters), expected);
    }
}
