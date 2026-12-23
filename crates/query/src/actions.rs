//! Actions: names for events that match one of several steps.

use serde::Deserialize;
use serde_json::Value;

use crate::filters::{Rules, Scope, element, properties, wrong};
use crate::hogql::Action;
use crate::hogql::ast::{CompareOp, Expr};
use crate::hogql::build::*;
use crate::hogql::error::Result;

/// As stored in `actions.steps`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Step {
    event: Option<String>,
    properties: Value,
    selector: Option<String>,
    tag_name: Option<String>,
    text: Option<String>,
    text_matching: Option<String>,
    href: Option<String>,
    href_matching: Option<String>,
    url: Option<String>,
    url_matching: Option<String>,
}

/// The steps of an action of the project. Null if they cannot be read.
pub(crate) fn read(action: &Action) -> Value {
    app_core::json::read(&action.steps).unwrap_or_default().0
}

/// The condition on events for `actions.steps`. An action without steps matches every
/// event, as in PostHog. The columns have no table: see `Target::action`.
pub(crate) fn steps(steps: &Value, rules: &Rules) -> Result<Expr> {
    let steps = Vec::<Step>::deserialize(steps)
        .map_err(|_| wrong("The steps of an action have the wrong format."))?;
    if steps.is_empty() {
        return Ok(true.into());
    }
    let steps = steps.iter().map(|step| one(step, rules));
    Ok(or(steps.collect::<Result<Vec<_>>>()?))
}

fn one(step: &Step, rules: &Rules) -> Result<Expr> {
    let mut all = vec![];
    // Empty text is a field that is not used.
    let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    if let Some(event) = given(&step.event) {
        all.push(eq(field(["event"]), event));
    }
    // Other events have no elements.
    if step.event.as_deref() == Some("$autocapture") {
        for (key, operator, text) in [
            ("selector", "exact", given(&step.selector)),
            ("tag_name", "exact", given(&step.tag_name)),
            (
                "href",
                matching(&step.href_matching, "exact"),
                given(&step.href),
            ),
            (
                "text",
                matching(&step.text_matching, "exact"),
                given(&step.text),
            ),
        ] {
            if let Some(text) = text {
                all.push(element(key, operator, &text.into(), rules)?);
            }
        }
    }
    if let Some(url) = given(&step.url) {
        let (op, url) = match matching(&step.url_matching, "icontains") {
            "exact" => (CompareOp::Eq, url),
            "regex" => (CompareOp::Regex, url),
            _ => (CompareOp::Like, format!("%{url}%")),
        };
        all.push(compare(op, property("$current_url"), url));
    }
    if !step.properties.is_null() {
        all.push(properties(&step.properties, Scope::Event, rules)?);
    }
    Ok(and(all))
}

/// As an operator of a filter.
fn matching(kind: &Option<String>, default: &'static str) -> &'static str {
    match kind.as_deref() {
        Some("exact") => "exact",
        Some("contains") => "icontains",
        Some("regex") => "regex",
        _ => default,
    }
}
