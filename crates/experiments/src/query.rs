//! The HogQL that counts what each variant did.
//!
//! Every query starts with `exposures`: one row for each person (or group) with the
//! variant and the time from which on their events count. The queries are texts in which
//! filters and values come from the syntax tree of `app-query`, which writes them safely.

use std::collections::HashMap;

use app_core::error::ApiError;
use app_query::engine::Target;
use app_query::filters::Scope;
use app_query::hogql::ast::{Call, Expr, ExprKind};
use app_query::hogql::{build, is_aggregate, parse_expr};
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

use crate::metric::{
    Breakdown, Criteria, EXPOSURE, Entity, FLAG_CALLED, Kind, Math, Metric, Node, Order, Outliers,
    StartHandling, Unit,
};
use crate::statistics::Quantile;

/// Stands for people who saw several variants.
pub const MULTIPLE: &str = "$multiple";

/// Stands for people without a value, as in PostHog.
const NO_VALUE: &str = "$$_posthog_breakdown_null_$$";

/// What all queries of an experiment need.
pub struct Plan<'a> {
    pub target: &'a Target,
    /// Steps of the actions that the metric and the criteria use.
    pub actions: &'a HashMap<i64, Value>,
    pub flag_key: &'a str,
    pub variants: &'a [String],
    /// The flag is for groups of this type, not for persons.
    pub group: Option<u8>,
    pub criteria: &'a Criteria,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub now: DateTime<Utc>,
    /// Leaves out people whose time window has not passed yet.
    pub only_matured: bool,
    /// Days before the exposure that are compared with what came after it.
    pub lookback: Option<i64>,
}

type Result<T> = std::result::Result<T, ApiError>;

fn invalid(detail: impl Into<String>) -> ApiError {
    ApiError::invalid("metric", detail)
}

pub fn text(value: &str) -> String {
    Expr::from(value).to_string()
}

pub fn time(value: DateTime<Utc>) -> String {
    Expr::from(value).to_string()
}

fn field(path: &[&str]) -> String {
    build::field(path.iter().copied()).to_string()
}

fn is_empty(filter: &Value) -> bool {
    match filter {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
        _ => false,
    }
}

impl Plan<'_> {
    fn entity(&self) -> String {
        match self.group {
            None => "events.person_id".to_owned(),
            Some(index) => format!("events.$group_{index}"),
        }
    }

    fn filter(&self, filter: &Value) -> Result<Option<String>> {
        if is_empty(filter) {
            return Ok(None);
        }
        let condition = self.target.filter("events", Scope::Event, filter);
        let condition = condition.map_err(|error| invalid(error.message))?;
        Ok(Some(format!("({condition})")))
    }

    fn all(parts: impl IntoIterator<Item = Option<String>>) -> String {
        let parts: Vec<String> = parts.into_iter().flatten().collect();
        match parts.is_empty() {
            true => "true".into(),
            false => format!("({})", parts.join(" AND ")),
        }
    }

    /// Events that this is about.
    fn node(&self, node: &Node) -> Result<String> {
        let (condition, properties) = match node {
            Node::Event(entity) => {
                let name = entity.event.as_deref().filter(|name| !name.is_empty());
                let name = name.map(|name| format!("events.event = {}", text(name)));
                (name, &entity.properties)
            }
            Node::Action(entity) => {
                let steps = entity.action().and_then(|id| self.actions.get(&id));
                // As in PostHog, an action that is gone matches nothing.
                let steps = steps.map_or(Ok("false".to_owned()), |steps| self.action(steps))?;
                (Some(steps), &entity.properties)
            }
            Node::Exposure {} => (None, &None),
        };
        let properties = self.filter(properties.as_ref().unwrap_or(&Value::Null))?;
        Ok(Self::all([condition, properties]))
    }

    /// One of the steps of an action.
    fn action(&self, steps: &Value) -> Result<String> {
        let condition = self.target.action("events", steps);
        let condition = condition.map_err(|error| invalid(error.message))?;
        Ok(format!("({condition})"))
    }

    fn test_accounts(&self) -> Result<Option<String>> {
        let filters = &self.target.team.test_account_filters;
        match self.criteria.without_test_accounts {
            true => self.filter(filters),
            false => Ok(None),
        }
    }

    /// From the start, or some days before it, to the end or `after` seconds later.
    fn between(&self, days_before: i64, after: i64) -> String {
        let from = self.from - Duration::days(days_before);
        let to = self.to + Duration::seconds(after);
        let (from, to) = (time(from), time(to));
        format!("events.timestamp >= {from} AND events.timestamp <= {to}")
    }

    fn variant(&self) -> String {
        match self.criteria.exposure {
            None => "events.properties.$feature_flag_response".into(),
            Some(_) => {
                let property = format!("$feature/{}", self.flag_key);
                field(&["events", "properties", &property])
            }
        }
    }

    /// Events that show a variant to somebody. `reads_calls`: the metric is about calls
    /// of flags itself, so their copies must not count as well.
    fn shown(&self, reads_calls: bool) -> Result<String> {
        let event = match &self.criteria.exposure {
            Some(node) => self.node(node)?,
            None => {
                let names = match reads_calls {
                    true => format!("events.event = {}", text(FLAG_CALLED)),
                    false => {
                        format!(
                            "events.event IN ({}, {})",
                            text(FLAG_CALLED),
                            text(EXPOSURE)
                        )
                    }
                };
                let key = text(self.flag_key);
                let properties = self.criteria.call_properties.as_ref();
                Self::all([
                    Some(names),
                    Some(format!("events.properties.$feature_flag = {key}")),
                    self.filter(properties.unwrap_or(&Value::Null))?,
                ])
            }
        };
        let variants: Vec<String> = self.variants.iter().map(|key| text(key)).collect();
        if variants.is_empty() {
            return Err(invalid("The feature flag has no variants."));
        }
        Ok(Self::all([
            Some(self.between(0, 0)),
            Some(event),
            self.test_accounts()?,
            Some(format!("{} IN ({})", self.variant(), variants.join(", "))),
            self.group
                .map(|index| format!("notEmpty(events.$group_{index})")),
        ]))
    }

    /// Events that begin the time in which others count.
    fn exposing(&self, reads_calls: bool) -> Result<String> {
        match &self.criteria.activation {
            None => self.shown(reads_calls),
            Some(node) => Ok(Self::all([
                Some(self.between(0, 0)),
                Some(self.node(node)?),
                self.test_accounts()?,
            ])),
        }
    }

    /// The values that people are divided by, as a list.
    fn breakdown(metric: &Metric) -> Result<Option<String>> {
        let value = |breakdown: &Breakdown| {
            let name = breakdown.name();
            let value = match breakdown.r#type.as_deref() {
                Some("person") => field(&["events", "person", "properties", &name]),
                Some("session") => field(&["events", "session", &name]),
                Some("group") => {
                    let group = format!("group_{}", breakdown.group_type_index.unwrap_or(0));
                    field(&["events", &group, "properties", &name])
                }
                Some("hogql") => {
                    let expr = parse_expr(&name);
                    inner(&expr.map_err(|error| invalid(error.describe(&name)))?)?
                }
                _ => field(&["events", "properties", &name]),
            };
            let nothing = text(NO_VALUE);
            Ok(format!("coalesce(toString({value}), {nothing})"))
        };
        let values: Result<Vec<String>> = metric.breakdowns().iter().map(value).collect();
        let values = values?;
        Ok((!values.is_empty()).then(|| format!("[{}]", values.join(", "))))
    }

    /// `exposures`, and what it needs. `window` is how long events of a person count.
    /// With a `breakdown`, it has one more column of this name, from the first exposure.
    fn exposures(&self, window: i64, reads_calls: bool, breakdown: Option<&str>) -> Result<String> {
        let by = breakdown.map_or(String::new(), |values| {
            format!(", argMin({values}, events.timestamp) AS breakdown")
        });
        let (entity, variant) = (self.entity(), self.variant());
        let shown = self.shown(reads_calls)?;
        let one = match self.criteria.first_seen {
            true => format!("argMin({variant}, events.timestamp)"),
            false => format!(
                "if(uniqExact({variant}) > 1, {}, argMin({variant}, events.timestamp))",
                text(MULTIPLE)
            ),
        };
        let matured = match self.only_matured && window > 0 {
            true => format!(
                " HAVING min(events.timestamp) <= {}",
                time(self.now - Duration::seconds(window))
            ),
            false => String::new(),
        };
        if self.criteria.activation.is_none() {
            return Ok(format!(
                "exposures AS (SELECT {entity} AS entity_id, {one} AS variant, \
                 min(events.timestamp) AS first_time, \
                 argMin(events.uuid, events.timestamp) AS first_uuid{by} \
                 FROM events WHERE {shown} GROUP BY {entity}{matured})"
            ));
        }
        let active = self.exposing(reads_calls)?;
        let matured = matured.replace("min(events.timestamp)", "min(active.time)");
        Ok(format!(
            "calls AS (SELECT {entity} AS entity_id, {one} AS variant, \
             min(events.timestamp) AS called{by} FROM events WHERE {shown} GROUP BY {entity}), \
             active AS (SELECT {entity} AS entity_id, events.timestamp AS time, \
             events.uuid AS uuid FROM events WHERE {active}), \
             exposures AS (SELECT calls.entity_id AS entity_id, any(calls.variant) AS variant, \
             min(active.time) AS first_time, argMin(active.uuid, active.time) AS first_uuid{} \
             FROM active INNER JOIN calls ON active.entity_id = calls.entity_id \
             WHERE active.time >= calls.called GROUP BY calls.entity_id{matured})",
            match breakdown {
                Some(_) => ", any(calls.breakdown) AS breakdown",
                None => "",
            }
        ))
    }

    /// Whether `node` counts calls of flags.
    fn reads_calls(&self, metric: &Metric) -> bool {
        let called = |name: &str| name == FLAG_CALLED;
        let steps = metric.action_ids().into_iter();
        let mut steps = steps.filter_map(|id| self.actions.get(&id)?.as_array());
        metric.events().into_iter().any(called)
            || steps.any(|steps| steps.iter().any(|step| step["event"] == FLAG_CALLED))
    }

    /// New people of each day, by variant.
    pub fn exposures_by_day(&self) -> Result<String> {
        let exposures = self.exposures(0, false, None)?;
        Ok(format!(
            "WITH {exposures} SELECT toDate(first_time) AS day, variant, count() AS people \
             FROM exposures GROUP BY day, variant ORDER BY day, variant LIMIT 50000"
        ))
    }

    /// The people that take part, as ids of persons.
    pub fn exposed_people(&self) -> Result<String> {
        Ok(format!(
            "WITH {} SELECT entity_id AS person_id FROM exposures",
            self.exposures(0, false, None)?
        ))
    }

    /// The table `exposures`, whose `entity_id` is a person. `None` if the flag is for groups.
    pub fn exposures_of_people(&self) -> Result<Option<String>> {
        match self.group {
            Some(_) => Ok(None),
            None => self.exposures(0, false, None).map(Some),
        }
    }

    /// Events with a session, of the 24 hours after somebody in `people` saw a variant.
    pub fn first_day(&self) -> String {
        const DAY: i64 = 24 * 60 * 60;
        format!(
            "{} AND events.timestamp >= people.first_time \
             AND events.timestamp < people.first_time + toIntervalSecond({DAY}) \
             AND notEmpty(events.$session_id)",
            self.between(0, DAY)
        )
    }

    /// Rows of variant, with breakdowns their values, people, sum, sum of squares, and more
    /// by the type of the metric.
    pub fn metric(&self, metric: &Metric) -> Result<String> {
        match &metric.kind {
            Kind::Quantile { source, quantile } => self.quantile(metric, source, *quantile),
            Kind::Mean {
                source,
                threshold,
                outliers,
            } => {
                let lookback = self.lookback_for(metric);
                self.values(metric, &[(source, *outliers)], *threshold, lookback)
            }
            Kind::Ratio {
                numerator,
                denominator,
                numerator_outlier_handling: top,
                denominator_outlier_handling: bottom,
            } => {
                let sides = [
                    (numerator, top.unwrap_or_default()),
                    (denominator, bottom.unwrap_or_default()),
                ];
                self.values(metric, &sides, None, None)
            }
            Kind::Funnel {
                series,
                funnel_order_type,
            } => self.funnel(metric, series, funnel_order_type.unwrap_or_default()),
            Kind::Retention {
                start_event,
                completion_event,
                retention_window_start: from,
                retention_window_end: to,
                retention_window_unit: unit,
                start_handling,
            } => {
                let last = *start_handling == Some(StartHandling::LastSeen);
                let window = (*from, *to, *unit);
                self.retention(metric, start_event, completion_event, window, last)
            }
        }
    }

    /// Days before the exposure that are used for this metric.
    pub fn lookback_for(&self, metric: &Metric) -> Option<i64> {
        // As in PostHog: before the activation of a funnel nothing is known.
        let is_unknown =
            self.criteria.activation.is_some() && matches!(metric.kind, Kind::Funnel { .. });
        self.lookback
            .filter(|_| supports_lookback(metric) && !is_unknown)
    }

    /// The numbers of a variant are about events here, and not about people.
    fn quantile(&self, metric: &Metric, source: &Node, level: f64) -> Result<String> {
        let (Node::Event(entity) | Node::Action(entity)) = source else {
            return Err(invalid("The metric needs an event."));
        };
        let window = metric.conversion_seconds();
        let breakdown = Self::breakdown(metric)?;
        let exposures = self.exposures(window, self.reads_calls(metric), breakdown.as_deref())?;
        let person = self.entity();
        let property = entity.math_property.as_deref().unwrap_or_default();
        let value = field(&["events", "properties", property]);
        let (range, condition) = (self.between(0, window), self.node(source)?);
        let end = match window {
            0 => String::new(),
            seconds => {
                format!(" AND rows.time < exposures.first_time + toIntervalSecond({seconds})")
            }
        };
        let levels = Quantile::levels(level);
        let levels: Vec<String> = levels.iter().map(|l| Expr::from(*l).to_string()).collect();
        let levels = levels.join(", ");
        let by = |table: &str| match breakdown {
            Some(_) => format!(", {table}.breakdown"),
            None => String::new(),
        };
        let named = |table: &str| match breakdown {
            Some(_) => format!(", {table}.breakdown AS breakdown"),
            None => String::new(),
        };
        let same = match breakdown {
            Some(_) => " AND shown.breakdown = grids.breakdown",
            None => "",
        };
        Ok(format!(
            "WITH {exposures}, \
             rows AS (SELECT {person} AS entity_id, events.timestamp AS time, \
             toFloat({value}) AS value FROM events WHERE {range} AND {condition}), \
             shown AS (SELECT exposures.variant AS variant, exposures.entity_id AS entity_id, \
             assumeNotNull(rows.value) AS value{} FROM rows INNER JOIN exposures \
             ON rows.entity_id = exposures.entity_id \
             WHERE rows.time >= exposures.first_time{end} AND rows.value IS NOT NULL), \
             grids AS (SELECT shown.variant AS variant{}, \
             quantilesExact({levels})(shown.value) AS grid FROM shown \
             GROUP BY shown.variant{}), \
             counted AS (SELECT shown.entity_id AS entity_id, \
             countIf(shown.value <= grids.grid[1]) AS below, count() AS total, \
             any(grids.grid) AS grid FROM shown INNER JOIN grids \
             ON shown.variant = grids.variant{same} GROUP BY shown.entity_id), \
             people AS (SELECT exposures.variant AS variant{}, \
             coalesce(counted.below, 0) AS below, coalesce(counted.total, 0) AS total, \
             counted.grid AS grid FROM exposures LEFT JOIN counted \
             ON exposures.entity_id = counted.entity_id) \
             SELECT variant{column}, count(), sum(below), sum(power(below, 2)), sum(total), \
             sum(power(total, 2)), sum(below * total), anyIf(grid, notEmpty(grid)) \
             FROM people WHERE variant != {} GROUP BY variant{column} \
             ORDER BY variant{column} LIMIT 50000",
            named("exposures"),
            named("shown"),
            by("shown"),
            named("exposures"),
            text(MULTIPLE),
            column = column_of(&breakdown),
        ))
    }

    /// Mean and ratio: one or two values for each person.
    fn values(
        &self,
        metric: &Metric,
        sides: &[(&Node, Outliers)],
        threshold: Option<f64>,
        lookback: Option<i64>,
    ) -> Result<String> {
        let window = metric.conversion_seconds();
        let breakdown = Self::breakdown(metric)?;
        let by = column_of(&breakdown);
        let mut parts =
            vec![self.exposures(window, self.reads_calls(metric), breakdown.as_deref())?];
        let mut joins = String::new();
        let mut names = Vec::new();
        for (index, (node, _)) in sides.iter().enumerate() {
            let (Node::Event(entity) | Node::Action(entity)) = node else {
                return Err(invalid("The metric needs an event."));
            };
            let value = Measure::of(entity)?;
            let condition = self.node(node)?;
            let range = self.between(lookback.unwrap_or(0), window);
            let person = self.entity();
            // A session counts once, from its first event on.
            parts.push(match &value.session {
                Some(property) => format!(
                    "rows_{index} AS (SELECT {person} AS entity_id, \
                     min(events.timestamp) AS time, toFloat(any({property})) AS value \
                     FROM events WHERE {range} AND {condition} AND notEmpty(events.$session_id) \
                     GROUP BY {person}, events.$session_id)"
                ),
                None => format!(
                    "rows_{index} AS (SELECT {person} AS entity_id, events.timestamp AS time, \
                     {} AS value FROM events WHERE {range} AND {condition})",
                    value.row
                ),
            });
            let end = match window {
                0 => String::new(),
                seconds => format!(
                    " AND rows_{index}.time < exposures.first_time + toIntervalSecond({seconds})"
                ),
            };
            let after = format!("rows_{index}.time >= exposures.first_time{end}");
            let mut sums = vec![(format!("side_{index}"), after)];
            if let Some(days) = lookback {
                let before = format!(
                    "rows_{index}.time < exposures.first_time AND rows_{index}.time >= \
                     exposures.first_time - toIntervalDay({days})"
                );
                sums.push(("before".to_owned(), before));
            }
            for (name, when) in sums {
                let total = (value.total)(&format!("rows_{index}.value"));
                parts.push(format!(
                    "{name} AS (SELECT exposures.entity_id AS entity_id, {total} AS value \
                     FROM rows_{index} INNER JOIN exposures \
                     ON rows_{index}.entity_id = exposures.entity_id WHERE {when} \
                     GROUP BY exposures.entity_id)"
                ));
                joins.push_str(&format!(
                    " LEFT JOIN {name} ON exposures.entity_id = {name}.entity_id"
                ));
                names.push(name);
            }
        }
        let values = names
            .iter()
            .map(|name| format!("toFloat(coalesce({name}.value, 0)) AS {name}_value"));
        let values: Vec<String> = values.collect();
        parts.push(format!(
            "people AS (SELECT exposures.variant AS variant, {}{} FROM exposures{joins})",
            values.join(", "),
            match breakdown {
                Some(_) => ", exposures.breakdown AS breakdown",
                None => "",
            }
        ));
        let mut source = "people";
        if sides.iter().any(|(_, outliers)| outliers.is_set()) {
            source = "limited";
            let mut bounds = Vec::new();
            let mut columns = vec!["people.variant AS variant".to_owned()];
            for (index, (_, outliers)) in sides.iter().enumerate() {
                let value = format!("side_{index}_value");
                let low = match outliers.lower_bound_percentile {
                    Some(level) => format!("quantileExact({})({value})", Expr::from(level)),
                    None => format!("min({value})"),
                };
                let high = match outliers.upper_bound_percentile {
                    Some(level) => {
                        let over = match outliers.ignore_zeros {
                            Some(true) => format!("if({value} != 0, {value}, NULL)"),
                            _ => value.clone(),
                        };
                        format!("quantileExact({})({over})", Expr::from(level))
                    }
                    None => format!("max({value})"),
                };
                bounds.push(format!("{low} AS low_{index}, {high} AS high_{index}"));
                columns.push(format!(
                    "least(greatest(bounds.low_{index}, people.{value}), bounds.high_{index}) \
                     AS {value}"
                ));
            }
            if lookback.is_some() {
                columns.push("people.before_value AS before_value".into());
            }
            // Each breakdown has limits of its own.
            let (group, join) = match breakdown {
                Some(_) => {
                    bounds.push("people.breakdown AS breakdown".into());
                    columns.push("people.breakdown AS breakdown".into());
                    (
                        " GROUP BY people.breakdown",
                        "INNER JOIN bounds ON people.breakdown = bounds.breakdown",
                    )
                }
                None => ("", "CROSS JOIN bounds"),
            };
            let (bounds, columns) = (bounds.join(", "), columns.join(", "));
            parts.push(format!("bounds AS (SELECT {bounds} FROM people{group})"));
            parts.push(format!("limited AS (SELECT {columns} FROM people {join})"));
        }
        let first = match threshold {
            Some(threshold) => format!("if(side_0_value >= {}, 1, 0)", Expr::from(threshold)),
            None => "side_0_value".to_owned(),
        };
        let second = match (sides.len(), lookback) {
            (2, _) => Some("side_1_value"),
            (_, Some(_)) => Some("before_value"),
            _ => None,
        };
        let more = second.map(|second| {
            format!(", sum({second}), sum(power({second}, 2)), sum({first} * {second})")
        });
        Ok(format!(
            "WITH {} SELECT variant{by}, count(), sum({first}), sum(power({first}, 2)){} \
             FROM {source} WHERE variant != {} GROUP BY variant{by} ORDER BY variant{by} \
             LIMIT 50000",
            parts.join(", "),
            more.unwrap_or_default(),
            text(MULTIPLE)
        ))
    }

    /// Whether an event can fit two steps of a funnel, or a step and the exposure.
    fn may_overlap(&self, series: &[Node]) -> bool {
        let own = self.criteria.activation.as_ref();
        let own = own.or(self.criteria.exposure.as_ref());
        let mut seen = match own {
            Some(_) => Vec::new(),
            None => vec![FLAG_CALLED, EXPOSURE],
        };
        own.into_iter().chain(series).any(|node| {
            let Node::Event(Entity {
                event: Some(name), ..
            }) = node
            else {
                return true;
            };
            let is_known = name.is_empty() || seen.contains(&name.as_str());
            seen.push(name);
            is_known
        })
    }

    fn funnel(&self, metric: &Metric, series: &[Node], order: Order) -> Result<String> {
        let window = metric.conversion_seconds();
        let reads_calls = self.reads_calls(metric);
        let breakdown = Self::breakdown(metric)?;
        let by = column_of(&breakdown);
        let lookback = self.lookback_for(metric);
        let exposures = self.exposures(window, reads_calls, breakdown.as_deref())?;
        let mut steps = vec![self.exposing(reads_calls)?];
        let range = self.between(lookback.unwrap_or(0), window);
        for node in series {
            steps.push(format!("({range} AND {})", self.node(node)?));
        }
        let count = steps.len();
        let numbered = steps.iter().enumerate();
        let columns = numbered.map(|(index, step)| format!("if({step}, 1, 0) AS step_{index}"));
        let columns: Vec<String> = columns.collect();
        // Events at the same time count in the order of the steps, so the number of the
        // step is in the last 5 bits.
        const TICKS: i64 = 32;
        let place = (0..count).rev().fold("0".to_owned(), |rest, index| {
            format!("if(step_{index} = 1, {index}, {rest})")
        });
        let conditions: Vec<String> = (0..count)
            .map(|index| format!("step_{index} = 1"))
            .collect();
        // Without a window, one that is long enough for everything.
        let seconds = if window == 0 {
            3 * 365 * 86_400
        } else {
            window
        };
        let span = seconds * 1_000_000 * TICKS + TICKS - 1;
        let reached = match order {
            Order::Ordered if !self.may_overlap(series) => {
                let after = match lookback {
                    None => "",
                    Some(_) => " AND events_of.time >= exposures.first_time",
                };
                let steps = conditions
                    .iter()
                    .map(|condition| format!("events_of.{condition}{after}"));
                let steps = steps.collect::<Vec<_>>().join(", ");
                format!("windowFunnel({span})(events_of.tick, {steps}) - 1")
            }
            Order::Ordered | Order::Strict => {
                // `windowFunnel` would let one event do several steps. As in PostHog, an event
                // takes each way through the funnel one step further at most. `state` has, for
                // each step, when the latest way that got there began, and the last step so far.
                let all = match lookback {
                    None => "groupArray(tuple(events_of.tick, events_of.steps))",
                    Some(_) => {
                        "groupArrayIf(tuple(events_of.tick, events_of.steps), \
                         events_of.time >= exposures.first_time)"
                    }
                };
                // Between the steps of a strict funnel there are no other steps.
                let missed = match order {
                    Order::Strict => "if(has(event.2, step - 1), began, 0)",
                    _ => "began",
                };
                let next = format!(
                    "arrayMap((began, before, step) -> if(has(event.2, step - 1) AND \
                     (step = 1 OR (before > 0 AND event.1 <= before + {span})), \
                     if(step = 1, event.1, before), {missed}), state.1, \
                     arrayPushFront(arrayPopBack(state.1), 0), arrayEnumerate(state.1))"
                );
                let furthest = "arrayMax(arrayMap((began, step) -> if(began > 0, step, 0), \
                                next, arrayEnumerate(next)))";
                format!(
                    "arrayFold((state, event) -> arrayMap(next -> \
                     tuple(next, greatest(state.2, {furthest})), [{next}])[1], arraySort({all}), \
                     tuple(arrayMap(i -> min(events_of.tick) * 0, range({count})), \
                     arrayCount(i -> i > 1, [1]))).2 - 1"
                )
            }
            Order::Unordered if self.may_overlap(series) => {
                // As in PostHog, an event counts for one step only: of those that it fits, for
                // the one that has waited the longest. So the same step twice needs two events.
                // `state` has the times of the events of each step, and the most steps so far.
                let all = "arraySort(groupArray(tuple(events_of.tick, events_of.steps)))";
                let nothing = "arraySlice(groupArray(events_of.tick), 1, 0)";
                let last = "arrayElement(kept, s + 1)";
                let oldest = format!(
                    "arraySort(s -> if(empty({last}), 0, arrayElement({last}, -1)), event.2)[1]"
                );
                let next = format!(
                    "arrayMap((times, step) -> if(step = {oldest} + 1, \
                     arrayPushBack(times, event.1), times), kept, arrayEnumerate(kept))"
                );
                let kept = format!(
                    "arrayMap(times -> arrayFilter(t -> t + {span} >= event.1, times), state.1)"
                );
                let step = format!(
                    "arrayMap(next -> tuple(next, greatest(state.2, \
                     arrayCount(times -> notEmpty(times), next))), \
                     arrayMap(kept -> {next}, [{kept}]))[1]"
                );
                format!(
                    "arrayFold((state, event) -> {step}, {all}, \
                     tuple(arrayMap(i -> {nothing}, range({count})), \
                     arrayCount(i -> i > 1, [1]))).2 - 1"
                )
            }
            Order::Unordered if window == 0 => {
                let steps = (0..count).map(|index| format!("max(events_of.step_{index})"));
                format!("{} - 1", steps.collect::<Vec<_>>().join(" + "))
            }
            // The most different steps in any stretch of time that is not longer.
            Order::Unordered => {
                let all = "groupArray(tuple(events_of.tick, events_of.steps))";
                format!(
                    "arrayMax(arrayMap(a -> arrayUniq(arrayFlatten(arrayMap(b -> b.2, \
                     arrayFilter(b -> b.1 >= a.1 AND b.1 <= a.1 + {span}, {all})))), {all})) - 1"
                )
            }
        };
        let list = (0..count).map(|index| format!("if(step_{index} = 1, {index}, -1)"));
        let list = list.collect::<Vec<_>>().join(", ");
        let last = count - 1;
        let done = format!("if(reached = {last}, 1, 0)");
        let person = self.entity();
        let some = format!("({})", steps.join(" OR "));
        let mut more = String::new();
        for step in 1..count {
            more.push_str(&format!(", countIf(reached >= {step})"));
        }
        let (mut columns_of_people, mut group) = (String::new(), String::new());
        if breakdown.is_some() {
            columns_of_people.push_str(", exposures.breakdown AS breakdown");
            group.push_str(", exposures.breakdown");
        }
        let mut since = "exposures.first_time".to_owned();
        if let Some(days) = lookback {
            // Whether they did the last step before they saw the experiment.
            columns_of_people.push_str(&format!(
                ", maxIf(1, events_of.step_{last} = 1 \
                 AND events_of.time < exposures.first_time) AS before"
            ));
            since.push_str(&format!(" - toIntervalDay({days})"));
            more.push_str(&format!(", sum(before), sum(before), sum({done} * before)"));
        }
        Ok(format!(
            "WITH {exposures}, marked AS (SELECT {person} AS entity_id, \
             events.timestamp AS time, {} FROM events WHERE {some}), \
             events_of AS (SELECT marked.*, \
             abs(toUnixTimestamp64Micro(time) * {TICKS} + {place}) AS tick, \
             arrayFilter(s -> s >= 0, [{list}]) AS steps FROM marked), \
             people AS (SELECT exposures.entity_id AS entity_id, exposures.variant AS variant, \
             {reached} AS reached{columns_of_people} FROM events_of INNER JOIN exposures \
             ON events_of.entity_id = exposures.entity_id \
             WHERE events_of.time >= {since} \
             GROUP BY exposures.entity_id, exposures.variant{group}) \
             SELECT variant{by}, count(), sum({done}), sum({done}){more} FROM people \
             WHERE variant != {} GROUP BY variant{by} ORDER BY variant{by} LIMIT 50000",
            columns.join(", "),
            text(MULTIPLE)
        ))
    }

    fn retention(
        &self,
        metric: &Metric,
        start: &Node,
        completion: &Node,
        (from, to, unit): (i64, i64, Unit),
        last_seen: bool,
    ) -> Result<String> {
        let window = metric.conversion_seconds();
        let length = to * unit.seconds();
        let breakdown = Self::breakdown(metric)?;
        let by = column_of(&breakdown);
        let exposures = self.exposures(0, self.reads_calls(metric), breakdown.as_deref())?;
        let (named, group) = match breakdown {
            Some(_) => (
                ", exposures.breakdown AS breakdown",
                ", exposures.breakdown",
            ),
            None => ("", ""),
        };
        let person = self.entity();
        let matured = match self.only_matured && length > 0 {
            true => time(self.now - Duration::seconds(length)),
            false => String::new(),
        };
        let starts = match start {
            Node::Exposure {} => {
                let matured = match matured.as_str() {
                    "" => String::new(),
                    limit => format!(" WHERE first_time <= {limit}"),
                };
                format!(
                    "starts AS (SELECT entity_id, variant, first_time AS time, \
                     first_uuid AS uuid{by} FROM exposures{matured})"
                )
            }
            node => {
                let (pick, limit) = match last_seen {
                    true => ("argMax", "max"),
                    false => ("argMin", "min"),
                };
                let end = match window {
                    0 => String::new(),
                    window => format!(
                        " AND first_rows.time <= exposures.first_time + toIntervalSecond({window})"
                    ),
                };
                let matured = match matured.as_str() {
                    "" => String::new(),
                    time => format!(" HAVING {limit}(first_rows.time) <= {time}"),
                };
                format!(
                    "first_rows AS (SELECT {person} AS entity_id, events.timestamp AS time, \
                     events.uuid AS uuid FROM events WHERE {} AND {}), \
                     starts AS (SELECT exposures.entity_id AS entity_id, \
                     exposures.variant AS variant, {limit}(first_rows.time) AS time, \
                     {pick}(first_rows.uuid, first_rows.time) AS uuid{named} \
                     FROM first_rows INNER JOIN exposures \
                     ON first_rows.entity_id = exposures.entity_id \
                     WHERE first_rows.time >= exposures.first_time{end} \
                     GROUP BY exposures.entity_id, exposures.variant{group}{matured})",
                    self.between(0, window),
                    self.node(node)?
                )
            }
        };
        // Days and hours count as those of the calendar: day 7 is any time on that day.
        let (function, buffer) = match unit {
            Unit::Day => ("toStartOfDay", unit.seconds()),
            Unit::Hour => ("toStartOfHour", unit.seconds()),
            _ => ("", 0),
        };
        let interval = |value: i64| format!("toInterval{}({value})", unit.name());
        Ok(format!(
            "WITH {exposures}, {starts}, \
             last_rows AS (SELECT {person} AS entity_id, events.timestamp AS time, \
             events.uuid AS uuid FROM events WHERE {} AND {}), \
             done AS (SELECT starts.entity_id AS entity_id, 1 AS value \
             FROM last_rows INNER JOIN starts ON last_rows.entity_id = starts.entity_id \
             WHERE last_rows.uuid != starts.uuid AND last_rows.time >= starts.time \
             AND last_rows.time <= starts.time + toIntervalSecond({}) \
             AND {function}(last_rows.time) >= {function}(starts.time) + {} \
             AND {function}(last_rows.time) <= {function}(starts.time) + {} \
             GROUP BY starts.entity_id), \
             people AS (SELECT starts.variant AS variant, coalesce(done.value, 0) AS kept{} \
             FROM starts LEFT JOIN done ON starts.entity_id = done.entity_id) \
             SELECT variant{by}, count(), sum(kept), sum(kept), count(), count(), sum(kept) \
             FROM people WHERE variant != {} GROUP BY variant{by} ORDER BY variant{by} \
             LIMIT 50000",
            self.between(0, window + length),
            self.node(completion)?,
            length + buffer,
            interval(from),
            interval(to),
            match breakdown {
                Some(_) => ", starts.breakdown AS breakdown",
                None => "",
            },
            text(MULTIPLE)
        ))
    }
}

fn column_of(breakdown: &Option<String>) -> &'static str {
    match breakdown {
        Some(_) => ", breakdown",
        None => "",
    }
}

/// Whether what people did before can make the result more exact.
fn supports_lookback(metric: &Metric) -> bool {
    match &metric.kind {
        Kind::Mean {
            source: Node::Event(entity) | Node::Action(entity),
            threshold: None,
            ..
        } => entity.session_property().is_none(),
        Kind::Funnel {
            funnel_order_type, ..
        } => *funnel_order_type != Some(Order::Unordered),
        _ => false,
    }
}

/// How the events of a person become one number.
struct Measure {
    /// Value of an event.
    row: String,
    /// Column of sessions, whose value counts once for each session.
    session: Option<String>,
    total: Box<dyn Fn(&str) -> String>,
}

impl Measure {
    fn of(entity: &Entity) -> Result<Self> {
        let sum = |value: &str| format!("sum(coalesce(toFloat({value}), 0))");
        let property = entity.math_property.as_deref().unwrap_or_default();
        let number = || {
            let property = field(&["events", "properties", property]);
            format!("coalesce(toFloat({property}), 0)")
        };
        let simple = |function: &'static str| -> Box<dyn Fn(&str) -> String> {
            Box::new(move |value| format!("coalesce({function}({value}), 0)"))
        };
        let distinct = || -> Box<dyn Fn(&str) -> String> {
            const NOBODY: &str = "00000000-0000-0000-0000-000000000000";
            Box::new(|value| {
                let nobody = text(NOBODY);
                format!("uniqExactIf({value}, toString({value}) NOT IN ('', {nobody}))")
            })
        };
        let numeric = matches!(entity.math(), Math::Sum | Math::Avg | Math::Min | Math::Max);
        let session = entity.session_property().filter(|_| numeric);
        let session = session.map(|name| field(&["events", "session", name]));
        let (row, total) = match entity.math() {
            Math::Total => ("1".to_owned(), Box::new(sum) as Box<dyn Fn(&str) -> String>),
            Math::Sum => (number(), Box::new(sum) as _),
            Math::Avg => (number(), simple("avg")),
            Math::Min => (number(), simple("min")),
            Math::Max => (number(), simple("max")),
            Math::UniqueSession => ("events.$session_id".into(), distinct()),
            Math::Dau => ("events.person_id".into(), distinct()),
            Math::UniqueGroup => {
                let index = entity.math_group_type_index.unwrap_or(0);
                (format!("events.$group_{index}"), distinct())
            }
            Math::Hogql => {
                let source = entity.math_hogql.as_deref().unwrap_or_default();
                let (row, total) = written(source)?;
                (row, total)
            }
        };
        Ok(Self {
            row,
            session,
            total,
        })
    }
}

type Total = Box<dyn Fn(&str) -> String>;

/// Splits `sum(properties.price * 2)` into the value of an event and what adds them up.
fn written(source: &str) -> Result<(String, Total)> {
    const COUNTS: [&str; 6] = [
        "uniq",
        "uniqif",
        "uniqexact",
        "uniqexactif",
        "count",
        "countif",
    ];
    let wrong = |error: app_query::hogql::Error| invalid(error.describe(source));
    let expr = parse_expr(source).map_err(wrong)?;
    let ExprKind::Call(call) = &expr.kind else {
        return inner(&expr).map(|row| (row, sum_of()));
    };
    if !is_aggregate(&call.name) {
        return inner(&expr).map(|row| (row, sum_of()));
    }
    if call.args.len() > 1 {
        return Err(invalid(
            "A HogQL metric can only have an aggregation with one argument.",
        ));
    }
    let row = match call.args.first() {
        Some(argument) => inner(argument)?,
        None => "1".to_owned(),
    };
    if call.filter.is_some() || call.over.is_some() {
        return Err(invalid("A HogQL metric cannot have FILTER or OVER."));
    }
    let counts = COUNTS.contains(&call.name.to_lowercase().as_str());
    let template = Expr::from(ExprKind::Call(Call {
        args: vec![build::field(["__value"])],
        ..call.clone()
    }));
    let template = template.to_string();
    let total = move |value: &str| {
        let value = match counts {
            true => value.to_owned(),
            false => format!("toFloat({value})"),
        };
        format!(
            "toFloat(coalesce({}, 0))",
            template.replace("__value", &value)
        )
    };
    Ok((row, Box::new(total)))
}

fn sum_of() -> Total {
    Box::new(|value| format!("sum(coalesce(toFloat({value}), 0))"))
}

fn inner(expr: &Expr) -> Result<String> {
    let mut expr = expr.clone();
    let mut nested = false;
    let checked = expr.visit_mut(&mut |expr| {
        nested |= matches!(&expr.kind, ExprKind::Call(call) if is_aggregate(&call.name))
            || matches!(&expr.kind, ExprKind::Subquery(_) | ExprKind::Placeholder(_));
        Ok(())
    });
    checked.map_err(|error| invalid(error.message))?;
    match nested {
        true => Err(invalid(
            "HogQL metric expressions must be a single aggregation, e.g. \
             sum(properties.revenue). Compound expressions like sum(a) / count() are not \
             supported.",
        )),
        false => Ok(expr.to_string()),
    }
}
