//! Events that a project does not want, by their name or person. PostHog calls it the event
//! filter, and the setting `event_filter` of an environment has the same form.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Name of the setting.
pub const SETTING: &str = "event_filter";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum EventFilter {
    Condition {
        field: Field,
        operator: Operator,
        value: String,
    },
    And {
        children: Vec<EventFilter>,
    },
    Or {
        children: Vec<EventFilter>,
    },
    Not {
        child: Box<EventFilter>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    EventName,
    DistinctId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
    Exact,
    Contains,
}

impl EventFilter {
    /// `None` if it is none, or one that cannot be read or has no conditions. Then all events
    /// are stored: what is dropped is gone for good.
    pub fn parse(value: &Value) -> Option<Self> {
        let filter = Self::deserialize(value).ok()?;
        (filter.is_valid() && filter.has_conditions()).then_some(filter)
    }

    fn is_valid(&self) -> bool {
        match self {
            // Every text contains an empty one.
            Self::Condition { value, .. } => !value.is_empty(),
            Self::And { children } | Self::Or { children } => children.iter().all(Self::is_valid),
            // An empty group matches nothing, and the opposite of that is every event.
            Self::Not { child } => child.is_valid() && child.is_full(),
        }
    }

    /// Whether there is no empty group in it.
    fn is_full(&self) -> bool {
        match self {
            Self::Condition { .. } => true,
            Self::And { children } | Self::Or { children } => {
                !children.is_empty() && children.iter().all(Self::is_full)
            }
            Self::Not { child } => child.is_full(),
        }
    }

    fn has_conditions(&self) -> bool {
        match self {
            Self::Condition { .. } => true,
            Self::And { children } | Self::Or { children } => {
                children.iter().any(Self::has_conditions)
            }
            Self::Not { child } => child.has_conditions(),
        }
    }

    /// Whether the event is to be dropped.
    pub fn matches(&self, event: &str, distinct_id: &str) -> bool {
        match self {
            Self::Condition {
                field,
                operator,
                value,
            } => {
                let text = match field {
                    Field::EventName => event,
                    Field::DistinctId => distinct_id,
                };
                match operator {
                    Operator::Exact => text == value,
                    Operator::Contains => text.contains(value.as_str()),
                }
            }
            // One without children drops nothing.
            Self::And { children } => {
                !children.is_empty() && children.iter().all(|one| one.matches(event, distinct_id))
            }
            Self::Or { children } => children.iter().any(|one| one.matches(event, distinct_id)),
            Self::Not { child } => !child.matches(event, distinct_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn condition(field: &str, operator: &str, value: &str) -> Value {
        json!({"type": "condition", "field": field, "operator": operator, "value": value})
    }

    #[test]
    fn drops_what_it_names() {
        let name = condition("event_name", "exact", "noise");
        let robot = condition("distinct_id", "contains", "robot-");
        let either = json!({"type": "or", "children": [name, robot]});
        let either = EventFilter::parse(&either).unwrap();
        assert!(either.matches("noise", "ann") && either.matches("sale", "a robot-7"));
        assert!(!either.matches("noise ", "ann") && !either.matches("Noise", "ann"));
        let both = json!({"type": "and", "children": [name, robot]});
        let both = EventFilter::parse(&both).unwrap();
        assert!(both.matches("noise", "robot-7") && !both.matches("noise", "ann"));
        let others = json!({"type": "not", "child": name});
        let others = EventFilter::parse(&others).unwrap();
        assert!(others.matches("sale", "ann") && !others.matches("noise", "ann"));
        // It is stored and sent as it came.
        assert_eq!(
            serde_json::to_value(&others).unwrap(),
            json!({"type": "not", "child": name})
        );
    }

    #[test]
    fn when_in_doubt_nothing_is_dropped() {
        let empty = json!({"type": "and", "children": []});
        let name = condition("event_name", "exact", "a");
        for value in [
            Value::Null,
            json!({}),
            json!("noise"),
            empty.clone(),
            json!({"type": "or", "children": [empty]}),
            json!({"type": "not", "child": empty}),
            // Next to a condition, and deeper: these would drop everything.
            json!({"type": "or", "children": [{"type": "not", "child": empty}, name]}),
            json!({"type": "not", "child": {"type": "and", "children": [name, empty]}}),
            json!({"type": "not", "child": {"type": "not", "child":
                {"type": "or", "children": [name, empty]}}}),
            condition("event_name", "contains", ""),
            condition("event_name", "regex", "a"),
            condition("properties", "exact", "a"),
        ] {
            assert_eq!(EventFilter::parse(&value), None, "{value}");
        }
        let mixed =
            json!({"type": "or", "children": [empty, condition("event_name", "exact", "a")]});
        let mixed = EventFilter::parse(&mixed).unwrap();
        assert!(mixed.matches("a", "x") && !mixed.matches("b", "x"));
    }
}
