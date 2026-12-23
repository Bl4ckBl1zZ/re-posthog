//! Metrics and exposure criteria, as PostHog stores them.

use app_core::error::ApiError;
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Math {
    /// The number of events.
    #[default]
    Total,
    Sum,
    Avg,
    Min,
    Max,
    UniqueSession,
    Dau,
    UniqueGroup,
    Hogql,
}

/// An event, or an action.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind")]
pub enum Node {
    #[serde(rename = "EventsNode")]
    Event(Entity),
    #[serde(rename = "ActionsNode")]
    Action(Entity),
    /// Only for the start of a retention: when the person saw the experiment.
    #[serde(rename = "ExperimentExposureNode")]
    Exposure {},
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Entity {
    /// Null: any event.
    pub event: Option<String>,
    /// Of an action.
    pub id: Option<Value>,
    #[serde(default)]
    pub properties: Option<Value>,
    #[serde(default)]
    pub math: Option<Math>,
    pub math_property: Option<String>,
    pub math_property_type: Option<String>,
    pub math_hogql: Option<String>,
    pub math_group_type_index: Option<u8>,
}

impl Entity {
    pub fn math(&self) -> Math {
        self.math.unwrap_or_default()
    }

    pub fn action(&self) -> Option<i64> {
        let id = self.id.as_ref()?;
        id.as_i64().or_else(|| id.as_str()?.parse().ok())
    }

    /// Such as the length of the session, which counts once per session.
    pub fn session_property(&self) -> Option<&str> {
        let name = self.math_property.as_deref()?;
        let typed = self.math_property_type.as_deref() == Some("session_properties");
        (typed || name == "$session_duration").then_some(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
}

impl Unit {
    pub fn seconds(self) -> i64 {
        match self {
            Self::Second => 1,
            Self::Minute => 60,
            Self::Hour => 3600,
            Self::Day => 86_400,
            Self::Week => 7 * 86_400,
            Self::Month => 30 * 86_400,
        }
    }

    /// Of HogQL's function `toInterval...`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Second => "Second",
            Self::Minute => "Minute",
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Outliers {
    pub lower_bound_percentile: Option<f64>,
    pub upper_bound_percentile: Option<f64>,
    pub ignore_zeros: Option<bool>,
}

impl Outliers {
    pub fn is_set(&self) -> bool {
        self.lower_bound_percentile.is_some() || self.upper_bound_percentile.is_some()
    }

    fn check(&self) -> Result<(), String> {
        let bounds = [self.lower_bound_percentile, self.upper_bound_percentile];
        if bounds.iter().flatten().any(|b| !(0.0..=1.0).contains(b)) {
            return Err("outlier bounds must be between 0 and 1.".into());
        }
        match bounds {
            [Some(low), Some(high)] if low > high => {
                Err("the lower outlier bound must not be above the upper one.".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Ordered,
    Unordered,
    Strict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartHandling {
    FirstSeen,
    LastSeen,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "metric_type", rename_all = "snake_case")]
pub enum Kind {
    Mean {
        source: Node,
        threshold: Option<f64>,
        #[serde(flatten)]
        outliers: Outliers,
    },
    Funnel {
        series: Vec<Node>,
        funnel_order_type: Option<Order>,
    },
    Ratio {
        numerator: Node,
        denominator: Node,
        #[serde(default)]
        numerator_outlier_handling: Option<Outliers>,
        #[serde(default)]
        denominator_outlier_handling: Option<Outliers>,
    },
    Retention {
        start_event: Node,
        completion_event: Node,
        retention_window_start: i64,
        retention_window_end: i64,
        retention_window_unit: Unit,
        start_handling: Option<StartHandling>,
    },
    /// Of the values of all events, such as the time in which 90% of the pages load.
    Quantile { source: Node, quantile: f64 },
}

/// What the people are divided by, from the event of their exposure.
#[derive(Debug, Clone, Deserialize)]
pub struct Breakdown {
    pub property: Value,
    pub r#type: Option<String>,
    pub group_type_index: Option<u8>,
}

impl Breakdown {
    pub fn name(&self) -> String {
        match &self.property {
            Value::String(name) => name.clone(),
            other => other.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct BreakdownFilter {
    #[serde(default)]
    breakdowns: Option<Vec<Breakdown>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Metric {
    #[serde(flatten)]
    pub kind: Kind,
    conversion_window: Option<i64>,
    conversion_window_unit: Option<Unit>,
    #[serde(default, rename = "breakdownFilter")]
    breakdown: Option<BreakdownFilter>,
}

/// 100 years, so that times can be added without a check.
const MAX_WINDOW: i64 = 100 * 365 * 86_400;

fn window(value: i64, unit: Unit) -> Result<i64, String> {
    let seconds = value.checked_mul(unit.seconds());
    let seconds = seconds.filter(|seconds| (0..=MAX_WINDOW).contains(seconds));
    seconds.ok_or_else(|| "a time window must be between 0 and 100 years.".into())
}

impl Metric {
    /// How long after their exposure events of a person count. 0: without an end.
    pub fn conversion_seconds(&self) -> i64 {
        match (self.conversion_window, self.conversion_window_unit) {
            (Some(value), Some(unit)) => window(value, unit).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn nodes(&self) -> Vec<&Node> {
        match &self.kind {
            Kind::Mean { source, .. } | Kind::Quantile { source, .. } => vec![source],
            Kind::Funnel { series, .. } => series.iter().collect(),
            Kind::Ratio {
                numerator,
                denominator,
                ..
            } => vec![numerator, denominator],
            Kind::Retention {
                start_event,
                completion_event,
                ..
            } => vec![start_event, completion_event],
        }
    }

    pub fn action_ids(&self) -> Vec<i64> {
        let nodes = self.nodes().into_iter();
        let ids = nodes.filter_map(|node| match node {
            Node::Action(action) => action.action(),
            _ => None,
        });
        ids.collect()
    }

    /// The names of the events it needs.
    pub fn events(&self) -> Vec<&str> {
        let nodes = self.nodes().into_iter();
        let names = nodes.filter_map(|node| match node {
            Node::Event(event) => event.event.as_deref(),
            _ => None,
        });
        names.filter(|name| !name.trim().is_empty()).collect()
    }

    pub fn breakdowns(&self) -> &[Breakdown] {
        let filter = self.breakdown.as_ref();
        filter
            .and_then(|filter| filter.breakdowns.as_deref())
            .unwrap_or_default()
    }

    /// For the people of all breakdowns together.
    pub fn without_breakdowns(&self) -> Self {
        Self {
            breakdown: None,
            ..self.clone()
        }
    }

    /// Reads a metric. The error is for the person who wrote it.
    pub fn parse(value: &Value) -> Result<Self, String> {
        let Some(object) = value.as_object() else {
            return Err("must be a dict".into());
        };
        match object.get("kind").and_then(Value::as_str) {
            Some("ExperimentMetric") => {}
            Some(old) if is_legacy(value) => {
                return Err(format!(
                    "legacy metric kind '{old}' is no longer supported. Use 'ExperimentMetric' instead."
                ));
            }
            _ => return Err("metric kind must be 'ExperimentMetric'".into()),
        }
        match object.get("metric_type").and_then(Value::as_str) {
            Some("mean" | "funnel" | "ratio" | "retention" | "quantile") => {}
            None => return Err("ExperimentMetric requires a metric_type".into()),
            Some(_) => {
                return Err(
                    "ExperimentMetric metric_type must be 'mean', 'funnel', 'ratio', \
                     'retention', or 'quantile'"
                        .into(),
                );
            }
        }
        let metric = Self::deserialize(value).map_err(|error| error.to_string())?;
        metric.check()?;
        Ok(metric)
    }

    fn check(&self) -> Result<(), String> {
        let is_retention = matches!(self.kind, Kind::Retention { .. });
        if self.breakdowns().len() > 3 {
            return Err("Maximum of 3 breakdowns are supported for experiment metrics".into());
        }
        for breakdown in self.breakdowns() {
            match breakdown.r#type.as_deref() {
                None | Some("event" | "person" | "session" | "hogql") => {}
                Some("group") if breakdown.group_type_index.is_some_and(|index| index < 5) => {}
                Some("group") => {
                    return Err("a group breakdown needs a group_type_index from 0 to 4.".into());
                }
                Some(other) => {
                    return Err(format!(
                        "{other} breakdowns are not supported for experiment metrics. Use an \
                         event or person property instead."
                    ));
                }
            }
        }
        for (index, node) in self.nodes().into_iter().enumerate() {
            match node {
                Node::Event(Entity { id: Some(id), .. }) if !id.is_null() => {
                    return Err(
                        "EventsNode does not accept an 'id' field. To reference an event, \
                                use {'kind': 'EventsNode', 'event': '<event_name>'} (omit 'id'). \
                                To reference an action, use {'kind': 'ActionsNode', 'id': \
                                <action_id>}."
                            .into(),
                    );
                }
                Node::Action(action) if action.action().is_none() => {
                    return Err("an ActionsNode needs the 'id' of an action.".into());
                }
                Node::Exposure {} if !is_retention || index != 0 => {
                    return Err("the exposure can only be the start of a retention metric.".into());
                }
                // `math` says nothing about a quantile.
                Node::Event(_) | Node::Action(_) if matches!(self.kind, Kind::Quantile { .. }) => {}
                Node::Event(entity) | Node::Action(entity) => check_math(entity)?,
                Node::Exposure {} => {}
            }
        }
        if let (Some(value), Some(unit)) = (self.conversion_window, self.conversion_window_unit) {
            window(value, unit)?;
        }
        match &self.kind {
            Kind::Quantile { source, quantile } => {
                if !(0.01..=0.99).contains(quantile) {
                    return Err("quantile must be between 0.01 and 0.99.".into());
                }
                let (Node::Event(entity) | Node::Action(entity)) = source else {
                    return Ok(());
                };
                if entity.math_property.as_deref().is_none_or(str::is_empty) {
                    let text = "a percentile metric needs a numeric property to measure \
                                (source.math_property).";
                    return Err(text.into());
                }
            }
            Kind::Mean {
                source,
                threshold,
                outliers,
            } => {
                outliers.check()?;
                let Some(threshold) = threshold else {
                    return Ok(());
                };
                if let Node::Event(entity) | Node::Action(entity) = source
                    && !matches!(entity.math(), Math::Sum | Math::Total)
                {
                    let text = "a threshold is only supported for sum or count (total) math types.";
                    return Err(text.into());
                }
                if *threshold <= 0.0 {
                    return Err("threshold must be a positive number.".into());
                }
                if outliers.is_set() {
                    let text = "a threshold cannot be combined with outlier handling \
                                (winsorization).";
                    return Err(text.into());
                }
            }
            Kind::Funnel { series, .. } => {
                if series.is_empty() {
                    return Err("funnel metrics require at least one step. The experiment \
                                exposure event is added as the initial step automatically."
                        .into());
                }
                if series.len() > 30 {
                    return Err("a funnel can have at most 30 steps.".into());
                }
            }
            Kind::Ratio {
                numerator_outlier_handling: top,
                denominator_outlier_handling: bottom,
                ..
            } => {
                for outliers in [top, bottom].into_iter().flatten() {
                    outliers.check()?;
                }
            }
            Kind::Retention {
                start_event,
                retention_window_start: start,
                retention_window_end: end,
                retention_window_unit: unit,
                start_handling,
                ..
            } => {
                window(*start, *unit)?;
                window(*end, *unit)?;
                if start > end {
                    return Err("the retention window ends before it starts.".into());
                }
                if matches!(start_event, Node::Exposure {}) {
                    if self.conversion_window.is_some() || self.conversion_window_unit.is_some() {
                        return Err("a conversion window cannot be combined with an experiment \
                                    exposure start. Retention already anchors on each user's \
                                    first exposure."
                            .into());
                    }
                    if *start_handling == Some(StartHandling::LastSeen) {
                        return Err("start_handling 'last_seen' cannot be combined with an \
                                    experiment exposure start. Retention always anchors on each \
                                    user's first exposure."
                            .into());
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_math(entity: &Entity) -> Result<(), String> {
    let has = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.trim().is_empty());
    match entity.math() {
        Math::Sum | Math::Avg | Math::Min | Math::Max if !has(&entity.math_property) => {
            Err("this math type needs a math_property.".into())
        }
        Math::Hogql if !has(&entity.math_hogql) => {
            Err("the math type 'hogql' needs math_hogql.".into())
        }
        Math::UniqueGroup if entity.math_group_type_index.is_none_or(|index| index > 4) => {
            Err("the math type 'unique_group' needs a math_group_type_index from 0 to 4.".into())
        }
        _ => Ok(()),
    }
}

/// Where `migrate copy` keeps the definition of a metric that it had to convert. It says
/// nothing about how the metric is calculated, and stays when somebody saves the metric.
pub const CONVERTED_FROM: &str = "converted_from";

/// A kind of metric that PostHog had first, and calculates no more either.
pub fn is_legacy(metric: &Value) -> bool {
    let kind = metric["kind"].as_str();
    matches!(
        kind,
        Some("ExperimentTrendsQuery" | "ExperimentFunnelsQuery")
    )
}

/// The metric with what the experiment changes about a shared metric.
pub fn with_link(query: &Value, metadata: &Value) -> Value {
    let mut query = query.clone();
    if let (Some(query), Some(breakdowns)) = (query.as_object_mut(), metadata.get("breakdowns")) {
        let filter = query.entry("breakdownFilter");
        let filter = filter.or_insert_with(|| Value::Object(Map::new()));
        if let Some(filter) = filter.as_object_mut() {
            filter.insert("breakdowns".into(), breakdowns.clone());
        }
    }
    query
}

/// Checks a list of metrics, and gives an own id to each that has none. What came from
/// PostHog and cannot be calculated may stay as it is in `known`, so that others can change.
pub fn check_list(
    value: &Value,
    known: &[&Value],
    attr: &str,
    seen: &mut Vec<String>,
) -> Result<Value, ApiError> {
    let Some(list) = value.as_array() else {
        return Err(ApiError::invalid(attr, "Metrics must be a list"));
    };
    if list.len() > 100 {
        return Err(ApiError::invalid(attr, "At most 100 metrics are allowed."));
    }
    let mut list = list.clone();
    for (index, metric) in list.iter_mut().enumerate() {
        let mut known = known.iter().filter_map(|list| list.as_array()).flatten();
        if let Err(error) = Metric::parse(metric)
            && !known.any(|known| known == metric)
        {
            let detail = format!("Invalid metric at index {index}: {error}");
            return Err(ApiError::invalid(attr, detail));
        }
        let id = metric["uuid"].as_str().unwrap_or_default().to_owned();
        let id = match id.is_empty() || seen.contains(&id) {
            true => uuid::Uuid::new_v4().to_string(),
            false => id,
        };
        metric["uuid"] = id.clone().into();
        seen.push(id);
    }
    Ok(list.into())
}

#[derive(Debug, Clone, Default)]
pub struct Criteria {
    pub without_test_accounts: bool,
    /// `None`: the flag was called.
    pub exposure: Option<Node>,
    /// Conditions on the call of the flag.
    pub call_properties: Option<Value>,
    /// What people must do after the flag was called, to count from then on.
    pub activation: Option<Node>,
    /// People who saw several variants count for the first one, and are not left out.
    pub first_seen: bool,
}

pub const FLAG_CALLED: &str = "$feature_flag_called";
/// PostHog's copy of it for experiments, in events that were migrated.
pub const EXPOSURE: &str = "$experiment_exposure";

impl Criteria {
    pub fn parse(value: &Value) -> Result<Self, String> {
        const FIELDS: [&str; 4] = [
            "activation_config",
            "exposure_config",
            "filterTestAccounts",
            "multiple_variant_handling",
        ];
        let empty = Map::new();
        let object = match value {
            Value::Null => &empty,
            Value::Object(object) => object,
            _ => return Err("exposure_criteria must be an object.".into()),
        };
        if let Some(unknown) = object.keys().find(|key| !FIELDS.contains(&key.as_str())) {
            let hint = match unknown == "properties" {
                true => {
                    " Property filters on the exposure event belong at \
                     exposure_criteria.exposure_config.properties."
                }
                false => "",
            };
            return Err(format!(
                "exposure_criteria contains unknown key(s): {unknown}.{hint} Allowed keys: {}.",
                FIELDS.join(", ")
            ));
        }
        let field = |name| object.get(name).filter(|value| !value.is_null());
        let mut criteria = Self {
            without_test_accounts: match field("filterTestAccounts") {
                None => true,
                Some(value) => value
                    .as_bool()
                    .ok_or("exposure_criteria.filterTestAccounts must be a boolean.")?,
            },
            first_seen: match field("multiple_variant_handling").map(Value::as_str) {
                None | Some(Some("exclude")) => false,
                Some(Some("first_seen")) => true,
                Some(_) => {
                    let text = "exposure_criteria.multiple_variant_handling must be 'exclude' \
                                or 'first_seen'.";
                    return Err(text.into());
                }
            },
            ..Self::default()
        };
        if let Some(config) = field("exposure_config") {
            match node(config, "exposure_config")? {
                Node::Event(event)
                    if matches!(event.event.as_deref(), Some(FLAG_CALLED | EXPOSURE)) =>
                {
                    criteria.call_properties = event.properties;
                }
                other => criteria.exposure = Some(other),
            }
        }
        if let Some(config) = field("activation_config") {
            if criteria.exposure.is_some() {
                return Err(
                    "exposure_criteria.activation_config requires the default exposure \
                            event; remove either the custom exposure_config or the \
                            activation_config."
                        .into(),
                );
            }
            criteria.activation = Some(node(config, "activation_config")?);
        }
        Ok(criteria)
    }

    pub fn action_ids(&self) -> Vec<i64> {
        let nodes = [&self.exposure, &self.activation].into_iter().flatten();
        let ids = nodes.filter_map(|node| match node {
            Node::Action(action) => action.action(),
            _ => None,
        });
        ids.collect()
    }
}

fn node(config: &Value, name: &str) -> Result<Node, String> {
    const HINT: &str = "Expected either an event-based config like {'kind': \
        'ExperimentEventExposureConfig', 'event': '<event_name>', 'properties': []} or an \
        action-based config like {'kind': 'ActionsNode', 'id': <action_id>}.";
    let fail = |what: &str| format!("exposure_criteria.{name} {what}. {HINT}");
    if !config.is_object() {
        return Err(fail("must be an object"));
    }
    let entity = Entity::deserialize(config).map_err(|error| fail(&error.to_string()))?;
    match config["kind"].as_str() {
        None | Some("ExperimentEventExposureConfig") => match &entity.event {
            Some(event) if !event.is_empty() => Ok(Node::Event(entity)),
            _ => Err(fail("needs an event")),
        },
        Some("ActionsNode") => match entity.action() {
            Some(_) => Ok(Node::Action(entity)),
            None => Err(fail("needs the id of an action")),
        },
        Some(_) => Err(fail(
            "has a wrong kind, which must be one of ['ExperimentEventExposureConfig', \
             'ActionsNode']",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn error(value: Value) -> String {
        Metric::parse(&value).unwrap_err()
    }

    #[test]
    fn wrong_metrics() {
        let event = json!({"kind": "EventsNode", "event": "buy"});
        let metric = |fields: Value| {
            let mut metric = json!({"kind": "ExperimentMetric"});
            for (key, value) in fields.as_object().unwrap() {
                metric[key] = value.clone();
            }
            metric
        };
        for (fields, expected) in [
            (json!({}), "requires a metric_type"),
            (json!({"metric_type": "x"}), "must be 'mean'"),
            (json!({"metric_type": "mean"}), "missing field"),
            (
                json!({"metric_type": "funnel", "series": []}),
                "at least one step",
            ),
            (
                json!({"metric_type": "quantile", "source": event, "quantile": 0.9}),
                "numeric property",
            ),
            (
                json!({"metric_type": "quantile", "quantile": 1,
                    "source": {"kind": "EventsNode", "event": "x", "math_property": "ms"}}),
                "between 0.01",
            ),
            (
                json!({"metric_type": "mean", "source": event, "breakdownFilter": {"breakdowns":
                    [{"property": "a"}, {"property": "b"}, {"property": "c"}, {"property": "d"}]}}),
                "Maximum of 3",
            ),
            (
                json!({"metric_type": "mean", "source": event, "breakdownFilter": {"breakdowns":
                    [{"property": "text", "type": "element"}]}}),
                "element breakdowns",
            ),
            (
                json!({"metric_type": "mean", "source": event, "threshold": 0}),
                "positive",
            ),
            (
                json!({"metric_type": "mean", "source": event, "threshold": 2,
                    "upper_bound_percentile": 0.9}),
                "cannot be combined",
            ),
            (
                json!({"metric_type": "mean", "source": event, "upper_bound_percentile": 9}),
                "between 0 and 1",
            ),
            (
                json!({"metric_type": "mean", "source": {"kind": "EventsNode", "id": 1}}),
                "does not accept an 'id'",
            ),
            (
                json!({"metric_type": "mean", "source": {"kind": "ActionsNode"}}),
                "needs the 'id'",
            ),
            (
                json!({"metric_type": "mean",
                    "source": {"kind": "EventsNode", "event": "x", "math": "sum"}}),
                "needs a math_property",
            ),
            (
                json!({"metric_type": "mean", "source": {"kind": "ExperimentExposureNode"}}),
                "start of a retention",
            ),
            (
                json!({"metric_type": "retention", "start_event": event, "completion_event": event,
                    "retention_window_start": 7, "retention_window_end": 1,
                    "retention_window_unit": "day"}),
                "ends before",
            ),
        ] {
            let text = error(metric(fields.clone()));
            assert!(text.contains(expected), "{fields}: {text}");
        }
        assert!(error(json!({"kind": "ExperimentTrendsQuery"})).contains("legacy"));
        assert!(error(json!([])).contains("dict"));
    }

    #[test]
    fn criteria() {
        let default = Criteria::parse(&Value::Null).unwrap();
        assert!(default.without_test_accounts && !default.first_seen);
        let call = json!({"exposure_config": {"event": "$feature_flag_called", "properties": [1]}});
        let call = Criteria::parse(&call).unwrap();
        assert!(call.exposure.is_none() && call.call_properties.is_some());
        for wrong in [
            json!([]),
            json!({"properties": []}),
            json!({"filterTestAccounts": 1}),
            json!({"exposure_config": {"kind": "ActionsNode"}}),
            json!({"exposure_config": {"kind": "Other", "event": "x"}}),
            json!({"exposure_config": {"event": "x"}, "activation_config": {"event": "y"}}),
            json!({"multiple_variant_handling": "last"}),
        ] {
            assert!(Criteria::parse(&wrong).is_err(), "{wrong}");
        }
    }
}
