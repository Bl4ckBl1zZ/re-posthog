//! Series for each value of a property.

use serde::Deserialize;
use serde_json::Value;

use crate::engine::Target;
use crate::filters::{cleaned, wrong};
use crate::hogql::ast::{CompareOp, Expr};
use crate::hogql::build::*;
use crate::hogql::{Error, PropertyOwner, PropertyType, parse_column};

pub(crate) const OTHER: &str = "$$_posthog_breakdown_other_$$";
pub(crate) const NONE: &str = "$$_posthog_breakdown_null_$$";
const MAX_LENGTH: i64 = 400;
const VALUES: usize = 25;

/// `breakdownFilter` of a query.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct BreakdownInput {
    breakdown: Value,
    breakdown_type: Option<String>,
    breakdown_group_type_index: Option<u8>,
    breakdown_histogram_bin_count: Option<u32>,
    breakdown_limit: Option<usize>,
    breakdown_normalize_url: Option<bool>,
    breakdown_path_cleaning: Option<bool>,
    breakdown_hide_other_aggregation: Option<bool>,
    breakdowns: Option<Vec<PartInput>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct PartInput {
    property: Value,
    r#type: Option<String>,
    group_type_index: Option<u8>,
    histogram_bin_count: Option<u32>,
    normalize_url: Option<bool>,
}

/// One property of a breakdown.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// The property itself.
    raw: Expr,
    /// As text, never NULL.
    text: Expr,
    /// The whole text, and empty instead of NULL.
    plain: Expr,
    is_bool: bool,
    pub bins: Option<u32>,
    /// The limits of the bins, once they are known.
    pub edges: Vec<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    /// The ids, and whether "all users" is one of them, as 0.
    Cohorts(Vec<i64>),
    Properties(Vec<Part>),
}

#[derive(Debug, Clone)]
pub(crate) struct Breakdown {
    pub kind: Kind,
    /// Values are lists.
    pub is_multiple: bool,
    pub limit: usize,
    pub hides_other: bool,
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// An expression that someone wrote, without a name that it may have.
pub(crate) fn written(source: &str) -> Result<Expr, Error> {
    let column = parse_column(source).map_err(|error| {
        let message = format!("In `{source}`: {}", error.message);
        Error {
            message,
            span: Default::default(),
            ..error
        }
    })?;
    crate::filters::unplaced(column.expr)
}

impl Part {
    fn new(input: &PartInput, cleans_paths: bool, target: &Target) -> Result<Self, Error> {
        let name = text(&input.property);
        let owner = input.r#type.as_deref().unwrap_or("event");
        let raw = match owner {
            "person" => field(["person", "properties", &name]),
            // 0 or 1, as a number.
            "session" if name == "$is_bounce" => call("toInt", [field(["session", &name])]),
            "session" => field(["session", &name]),
            "group" => {
                let index = input.group_type_index;
                let index = index.ok_or_else(|| wrong("The breakdown has no group type."))?;
                match name.as_str() {
                    "$group_key" => field([format!("$group_{index}")]),
                    _ => field([&format!("group_{index}"), "properties", &name]),
                }
            }
            "hogql" | "event_metadata" => written(&name)?,
            "element" => match name.as_str() {
                "href" => field(["elements_chain_href"]),
                "text" => call(
                    "arrayElement",
                    [field(["elements_chain_texts"]), 1i64.into()],
                ),
                "tag_name" => call(
                    "extract",
                    [
                        field(["elements_chain"]),
                        "(?:^|;)([A-Za-z][A-Za-z0-9_-]*)(?:[.]|$|:|;)".into(),
                    ],
                ),
                _ => {
                    let message = format!("Elements cannot be broken down by `{name}`.");
                    return Err(wrong(message).suggest("Use `tag_name`, `text` or `href`."));
                }
            },
            "event" => field(["properties", &name]),
            other => {
                return Err(wrong(format!("Breakdowns by `{other}` are not supported.")));
            }
        };
        let owner = match (owner, input.group_type_index) {
            ("event", _) => Some(PropertyOwner::Event),
            ("person", _) => Some(PropertyOwner::Person),
            ("group", Some(index)) => Some(PropertyOwner::Group(index)),
            _ => None,
        };
        let types = &target.environment.property_types;
        let kind = owner.and_then(|owner| types.get(&(owner, name)));
        let mut value = raw.clone();
        if cleans_paths {
            value = cleaned(value, &target.rules());
        }
        if input.normalize_url == Some(true) {
            let trimmed = call("trimRight", [value, "/?#".into()]);
            let empty = call("empty", [trimmed.clone()]);
            value = call("if", [empty, "/".into(), trimmed]);
        }
        let whole = call("toString", [value]);
        let short = call("left", [whole.clone(), MAX_LENGTH.into()]);
        let known = call("nullIf", [short, "".into()]);
        Ok(Self {
            raw,
            text: call("ifNull", [known, NONE.into()]),
            plain: call("ifNull", [whole, "".into()]),
            is_bool: kind == Some(&PropertyType::Boolean),
            bins: input.histogram_bin_count.filter(|count| *count > 0),
            edges: vec![],
        })
    }

    /// For the limits of the bins.
    pub fn number(&self) -> Expr {
        call("toFloat", [self.raw.clone()])
    }

    /// The bins of equal width between the lowest and the highest value.
    pub fn set_bins(&mut self, low: Option<f64>, high: Option<f64>) {
        let (Some(low), Some(high), Some(count)) = (low, high, self.bins) else {
            return;
        };
        let count = count.min(1000);
        let width = (high - low) / f64::from(count);
        let edge = |index: u32| width * f64::from(index) + low;
        self.edges = (0..count)
            .map(|index| {
                // The highest value belongs to the last bin.
                let more = if index + 1 == count { 0.01 } else { 0.0 };
                (edge(index), edge(index + 1) + more)
            })
            .collect();
    }

    /// The value as text.
    pub fn value(&self) -> Expr {
        if self.bins.is_none() {
            return self.text.clone();
        }
        let ends = array(self.edges.iter().map(|(_, high)| (*high).into()));
        let names = self
            .edges
            .iter()
            .map(|(low, high)| format!("[{low},{high}]"));
        let names = array(names.map(Expr::from));
        if self.edges.is_empty() {
            return NONE.into();
        }
        let inside = lambda(["x"], compare(CompareOp::Lt, self.number(), field(["x"])));
        let index = call("arrayFirstIndex", [inside, ends]);
        let name = call("arrayElement", [names, index]);
        let missing = compare(CompareOp::Eq, self.number(), null());
        call("if", [missing, NONE.into(), name])
    }

    /// Whether an event has this value, as the results name it.
    pub fn is(&self, value: &str) -> Result<Option<Expr>, Error> {
        if value == OTHER {
            return Ok(None);
        }
        if self.bins.is_none() {
            let value = match (self.is_bool, value) {
                (true, "1") => "true",
                (true, "0") => "false",
                _ => value,
            };
            return Ok(Some(eq(self.text.clone(), value)));
        }
        if value == NONE {
            return Ok(Some(compare(CompareOp::Eq, self.number(), null())));
        }
        if value == r#"["",""]"# {
            return Ok(None);
        }
        let edges: (f64, f64) = serde_json::from_str(value)
            .map_err(|_| wrong("The value of the breakdown is not a range of numbers."))?;
        Ok(Some(and([
            compare(CompareOp::GtEq, self.number(), edges.0),
            compare(CompareOp::Lt, self.number(), edges.1),
        ])))
    }
}

impl Breakdown {
    /// `None` if there is no breakdown.
    pub fn new(
        input: Option<&BreakdownInput>,
        target: &Target,
        limit: Option<usize>,
    ) -> Result<Option<Self>, Error> {
        let Some(input) = input else { return Ok(None) };
        let parts = input.breakdowns.as_deref().unwrap_or_default();
        let is_multiple = !parts.is_empty();
        let mut limit = limit
            .or(input.breakdown_limit)
            .filter(|limit| *limit > 0)
            .unwrap_or(VALUES)
            .min(1000);
        let cleans_paths = input.breakdown_path_cleaning == Some(true);
        let is_cohort = |part: &PartInput| part.r#type.as_deref() == Some("cohort");
        // The same as `breakdown_type: "cohort"` with a list of ids.
        let are_cohorts = is_multiple && parts.iter().all(is_cohort);
        let kind = if are_cohorts {
            let ids = parts.iter().map(|part| &part.property);
            Self::cohorts(ids, &mut limit)?
        } else if is_multiple {
            let parts = parts.iter().take(3);
            let parts = parts.map(|part| Part::new(part, cleans_paths, target));
            Kind::Properties(parts.collect::<Result<_, _>>()?)
        } else if crate::filters::is_empty(&input.breakdown) {
            return Ok(None);
        } else if input.breakdown_type.as_deref() == Some("cohort") {
            let list = match &input.breakdown {
                Value::Array(list) => list.as_slice(),
                one => std::slice::from_ref(one),
            };
            Self::cohorts(list.iter(), &mut limit)?
        } else {
            let property = match &input.breakdown {
                Value::Array(list) => list.first().cloned().unwrap_or_default(),
                one => one.clone(),
            };
            let part = PartInput {
                property,
                r#type: input.breakdown_type.clone(),
                group_type_index: input.breakdown_group_type_index,
                histogram_bin_count: input.breakdown_histogram_bin_count,
                normalize_url: input.breakdown_normalize_url,
            };
            Kind::Properties(vec![Part::new(&part, cleans_paths, target)?])
        };
        Ok(Some(Self {
            kind,
            is_multiple: is_multiple && !are_cohorts,
            limit,
            hides_other: input.breakdown_hide_other_aggregation == Some(true),
        }))
    }

    fn cohorts<'v>(
        list: impl Iterator<Item = &'v Value>,
        limit: &mut usize,
    ) -> Result<Kind, Error> {
        let ids = list.map(|value| match value.as_str() {
            Some("all") => Ok(0),
            _ => super::nodes::id(value)
                .ok_or_else(|| wrong("A breakdown by cohorts needs their ids.")),
        });
        let ids: Vec<i64> = ids.collect::<Result<_, _>>()?;
        *limit = ids.len().max(*limit);
        Ok(Kind::Cohorts(ids))
    }

    /// Funnels have lists of values, except for groups, and at most 25 without "Other".
    pub fn for_funnel(
        input: Option<&BreakdownInput>,
        target: &Target,
    ) -> Result<Option<Self>, Error> {
        let Some(input) = input else { return Ok(None) };
        let kind = input.breakdown_type.as_deref();
        let mut input = input.clone();
        input.breakdown_histogram_bin_count = None;
        if input.breakdowns.as_ref().is_none_or(Vec::is_empty)
            && kind != Some("cohort")
            && let Value::Array(names) = &input.breakdown
        {
            let part = |name: &Value| PartInput {
                property: name.clone(),
                r#type: input.breakdown_type.clone(),
                group_type_index: input.breakdown_group_type_index,
                histogram_bin_count: None,
                normalize_url: input.breakdown_normalize_url,
            };
            input.breakdowns = Some(names.iter().map(part).collect());
        }
        for part in input.breakdowns.iter_mut().flatten() {
            part.histogram_bin_count = None;
        }
        let mut made = Self::new(Some(&input), target, None)?;
        if let Some(made) = &mut made {
            made.is_multiple |= kind != Some("group");
        }
        Ok(made)
    }

    /// All values as one list of whole texts. Missing ones are empty.
    pub fn plain_values(&self) -> Expr {
        array(self.parts().iter().map(|part| part.plain.clone()))
    }

    pub fn parts(&self) -> &[Part] {
        match &self.kind {
            Kind::Properties(parts) => parts,
            Kind::Cohorts(_) => &[],
        }
    }

    /// All values as one list of texts.
    pub fn values(&self) -> Expr {
        array(self.parts().iter().map(Part::value))
    }

    /// Whether an event has the values of a data point: a text or a list of them.
    pub fn matches(&self, value: &Value) -> Result<Vec<Expr>, Error> {
        match &self.kind {
            Kind::Cohorts(_) => Ok(cohort(value)?.into_iter().collect()),
            Kind::Properties(parts) => {
                let values = match value {
                    Value::Array(list) => list.iter().map(text).collect(),
                    one => vec![text(one)],
                };
                let found = parts
                    .iter()
                    .zip(values)
                    .map(|(part, value)| part.is(&value));
                Ok(found
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .flatten()
                    .collect())
            }
        }
    }

    /// The value as it is in the results.
    pub fn result(&self, values: &[String]) -> Value {
        match &self.kind {
            Kind::Cohorts(_) => match values.first().map(String::as_str) {
                Some("0") | None => "all".into(),
                Some(id) => id.parse::<i64>().map_or(Value::Null, Value::from),
            },
            Kind::Properties(parts) => {
                let mut list: Vec<Value> = parts
                    .iter()
                    .zip(values)
                    .map(|(part, value)| match (part.is_bool, value.as_str()) {
                        (true, "1") => "true".into(),
                        (true, "0") => "false".into(),
                        (_, value) => value.into(),
                    })
                    .collect();
                match (self.is_multiple, list.len()) {
                    (false, 1..) => list.swap_remove(0),
                    _ => Value::Array(list),
                }
            }
        }
    }

    pub fn label(&self, values: &[String], target: &Target) -> String {
        match (&self.kind, self.result(values)) {
            (Kind::Cohorts(_), Value::Number(id)) => {
                let mut cohorts = target.environment.cohorts.iter();
                let cohort = cohorts.find(|cohort| Some(cohort.id) == id.as_i64());
                cohort.map_or_else(|| id.to_string(), |cohort| cohort.name.clone())
            }
            (Kind::Cohorts(_), _) => "all users".to_owned(),
            (_, Value::Array(list)) => list.iter().map(text).collect::<Vec<_>>().join("::"),
            (_, value) => text(&value),
        }
    }
}

/// The person is in the cohort of a breakdown value. `None` for all users.
pub(crate) fn cohort(value: &Value) -> Result<Option<Expr>, Error> {
    if value.as_str() == Some("all") {
        return Ok(None);
    }
    let id =
        super::nodes::id(value).ok_or_else(|| wrong("The breakdown needs the id of a cohort."))?;
    Ok((id != 0).then(|| compare(CompareOp::InCohort, field(["person_id"]), id)))
}

pub(crate) fn is_other(value: &Value) -> bool {
    match value {
        Value::Array(list) => list.iter().any(is_other),
        value => value.as_str() == Some(OTHER),
    }
}
