//! What an insight counts: events, actions, or groups of both.

use serde::Deserialize;
use serde_json::Value;

use crate::engine::Target;
use crate::filters::{Scope, wrong};
use crate::hogql::Error;
use crate::hogql::ast::Expr;
use crate::hogql::build::*;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Node {
    pub kind: String,
    pub event: Option<String>,
    pub id: Value,
    pub name: Option<String>,
    pub custom_name: Option<String>,
    pub properties: Value,
    #[serde(rename = "fixedProperties")]
    pub fixed_properties: Value,
    pub math: Option<String>,
    pub math_property: Option<String>,
    pub math_property_type: Option<String>,
    pub math_hogql: Option<String>,
    pub math_group_type_index: Option<u8>,
    pub math_multiplier: Option<f64>,
    pub math_property_revenue_currency: Value,
    pub nodes: Vec<Node>,
    pub operator: Option<String>,
    #[serde(rename = "optionalInFunnel")]
    pub optional_in_funnel: Option<bool>,
}

/// A whole number, also as text or as `5.0`.
pub(crate) fn id(value: &Value) -> Option<i64> {
    let number = match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    (number.fract() == 0.0 && number.abs() < 1e15).then_some(number as i64)
}

impl Node {
    pub fn math(&self) -> &str {
        self.math.as_deref().unwrap_or("total")
    }

    fn action<'a>(&self, target: &'a Target) -> Option<&'a crate::hogql::Action> {
        let wanted = id(&self.id)?;
        let mut actions = target.environment.actions.iter();
        actions.find(|action| action.id == wanted)
    }

    /// Whether the action still exists, if it is one.
    pub fn exists(&self, target: &Target) -> bool {
        self.kind != "ActionsNode" || self.action(target).is_some()
    }

    /// Which events belong to it, without its property filters. `None` for all.
    pub fn which(&self, target: &Target) -> Result<Option<Expr>, Error> {
        match self.kind.as_str() {
            "EventsNode" => Ok(self
                .event
                .as_deref()
                .map(|event| eq(field(["event"]), event))),
            "ActionsNode" => match self.action(target) {
                Some(action) => target.action("events", &action.steps).map(Some),
                None => Ok(Some(false.into())),
            },
            "GroupNode" => {
                if self.operator.as_deref().is_some_and(|op| op != "OR") {
                    return Err(wrong("Groups of events can only be combined with OR."));
                }
                let known = self.nodes.iter().filter(|node| node.exists(target));
                let mut all = vec![];
                for node in known {
                    // As in PostHog, "all events" does not count in a group.
                    if let Some(which) = node.which(target)? {
                        let filters = target.filter("events", Scope::Event, &node.properties)?;
                        all.push(and([which, filters]));
                    }
                }
                Ok((!all.is_empty()).then(|| or(all)))
            }
            "DataWarehouseNode" => Err(wrong("There are no external tables here.")),
            other => Err(wrong(format!("There are no series of kind `{other}`."))),
        }
    }

    /// The conditions of its property filters.
    pub fn filters(&self, target: &Target) -> Result<Vec<Expr>, Error> {
        [&self.properties, &self.fixed_properties]
            .into_iter()
            .filter(|filter| !crate::filters::is_empty(filter))
            .map(|filter| target.filter("events", Scope::Event, filter))
            .collect()
    }

    /// All conditions on the event.
    pub fn condition(&self, target: &Target) -> Result<Expr, Error> {
        let which = self.which(target)?;
        Ok(and(which.into_iter().chain(self.filters(target)?)))
    }

    /// The name of the event or action. `None` for all events.
    pub fn event_name(&self, target: &Target) -> Option<String> {
        match self.kind.as_str() {
            "ActionsNode" => self.action(target).map(|action| action.name.clone()),
            "GroupNode" => {
                let names = self.nodes.iter().map(|node| {
                    let name = node.event_name(target);
                    name.unwrap_or_else(|| match node.kind.as_str() {
                        "ActionsNode" => "Unnamed action".to_owned(),
                        _ => "All events".to_owned(),
                    })
                });
                Some(names.collect::<Vec<_>>().join(", "))
            }
            _ => self.event.clone(),
        }
    }

    /// The name that someone gave the series, if it is another.
    pub fn given_name(&self, target: &Target) -> Option<String> {
        let filled = |name: &&String| !name.is_empty();
        self.custom_name
            .as_ref()
            .filter(filled)
            .or_else(|| {
                let own = self.event_name(target);
                let name = self.name.as_ref().filter(filled);
                name.filter(|name| own.as_ref() != Some(*name))
            })
            .cloned()
    }
}
