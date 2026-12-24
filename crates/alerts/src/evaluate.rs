//! Compares the result of an insight with the limits of an alert. Conditions, limits and
//! texts follow PostHog's `alerts/backend/evaluation`. Nothing here reads a database.

use app_core::query::QueryResponse;
use serde_json::{Value, json};

use crate::detector::Detector;
use crate::notice::cut;

/// More than these are only counted.
const MAX_BREACHES: usize = 5;
/// Characters of a name. It can be a property of an event, which strangers send, and each check
/// keeps some of them.
const MAX_LABEL: usize = 400;

/// Trends that show one number for the whole time.
const TOTALS: [&str; 8] = [
    "BoldNumber",
    "ActionsPie",
    "ActionsDonut",
    "ActionsProportionBar",
    "ActionsBarValue",
    "ActionsTable",
    "WorldMap",
    "CalendarHeatmap",
];

/// The query itself, without the nodes that say how to show it.
pub fn source(mut query: &Value) -> &Value {
    for _ in 0..5 {
        match query.get("source") {
            Some(source) if source.get("kind").is_some() => query = source,
            _ => break,
        }
    }
    query
}

fn text<'a>(value: &'a Value, path: &str) -> &'a str {
    value.pointer(path).and_then(Value::as_str).unwrap_or("")
}

fn flag(value: &Value, path: &str) -> bool {
    value.pointer(path).and_then(Value::as_bool) == Some(true)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        // Decimals and large integers of ClickHouse.
        Value::String(text) => text
            .trim()
            .parse()
            .ok()
            .filter(|value: &f64| value.is_finite()),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Condition {
    Absolute,
    Increase,
    Decrease,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Limits {
    is_percentage: bool,
    lower: Option<f64>,
    upper: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
enum Rows {
    First,
    Last,
    Any,
}

#[derive(Debug, Clone, PartialEq)]
enum Shape {
    /// Values over time.
    Series,
    /// One value for each series.
    Total,
    Steps {
        step: Option<usize>,
        from_previous: bool,
    },
    Table {
        rows: Rows,
        column: Option<String>,
        label: Option<String>,
    },
}

/// What an alert looks at. Made when it is saved, to refuse what cannot work, and again
/// for every check, since the insight can change.
#[derive(Debug)]
pub struct Plan {
    shape: Shape,
    condition: Condition,
    limits: Option<Limits>,
    detector: Option<Detector>,
    series: usize,
    has_breakdown: bool,
    interval: Option<String>,
    /// How many of the last values are left out.
    skipped: usize,
    /// It is about the period that is still going on.
    is_current: bool,
    unit: &'static str,
    /// For `filters_override`: only as much time as is needed.
    pub filters: Option<Value>,
}

/// The parts of an alert that say when it fires.
pub struct Settings<'a> {
    pub query: &'a Value,
    pub condition: &'a Value,
    pub threshold: Option<&'a Value>,
    pub config: Option<&'a Value>,
    pub detector: Option<&'a Value>,
    pub delay: i32,
}

/// The field of the alert, and what is wrong with it.
pub type Problem = (&'static str, String);

impl Plan {
    pub fn new(settings: &Settings<'_>) -> Result<Self, Problem> {
        let problem = |field, text: &str| Err((field, text.to_owned()));
        let query = source(settings.query);
        let none = Value::Null;
        let config = settings.config.unwrap_or(&none);
        let kind = text(query, "/kind");
        let detector = match settings.detector {
            Some(detector) => {
                Some(Detector::read(detector).map_err(|error| ("detector_config", error))?)
            }
            None => None,
        };
        let condition = match text(settings.condition, "/type") {
            "absolute_value" => Condition::Absolute,
            "relative_increase" => Condition::Increase,
            "relative_decrease" => Condition::Decrease,
            "" if detector.is_some() => Condition::Absolute,
            _ => {
                return problem(
                    "condition",
                    "The type must be absolute_value, relative_increase or relative_decrease.",
                );
            }
        };
        let limits = match settings.threshold {
            Some(threshold) => limits(threshold)?,
            None => None,
        };
        if detector.is_none() && limits.is_none() {
            return problem("threshold", "Set a lower or an upper limit.");
        }
        let is_percentage = limits.is_some_and(|limits| limits.is_percentage);
        if detector.is_none() && condition == Condition::Absolute && is_percentage {
            return problem(
                "threshold",
                "A limit in percent needs a comparison with the period before.",
            );
        }

        let wanted = match kind {
            "TrendsQuery" => "TrendsAlertConfig",
            "HogQLQuery" => "HogQLAlertConfig",
            "FunnelsQuery" => "FunnelsAlertConfig",
            _ => {
                return problem(
                    "insight",
                    "Alerts work with trends, funnels and SQL insights.",
                );
            }
        };
        if !config.is_null() && text(config, "/type") != wanted {
            return problem(
                "config",
                &format!("The type must be {wanted} for this insight."),
            );
        }
        let mut plan = Self {
            shape: Shape::Series,
            condition,
            limits,
            detector,
            series: 0,
            has_breakdown: false,
            interval: None,
            skipped: 0,
            is_current: false,
            unit: "",
            filters: None,
        };
        let ongoing = flag(config, "/check_ongoing_interval");
        match kind {
            "TrendsQuery" => {
                let index = config.get("series_index").unwrap_or(&none);
                plan.series = match index {
                    Value::Null => 0,
                    index => match index.as_u64() {
                        Some(index) => index as usize,
                        None => return problem("config", "series_index must be a number from 0."),
                    },
                };
                plan.has_breakdown = !text(query, "/breakdownFilter/breakdown").is_empty()
                    || ["/breakdownFilter/breakdown", "/breakdownFilter/breakdowns"]
                        .iter()
                        .any(|path| {
                            let list = query.pointer(path).and_then(Value::as_array);
                            list.is_some_and(|list| !list.is_empty())
                        });
                if TOTALS.contains(&text(query, "/trendsFilter/display")) {
                    plan.shape = Shape::Total;
                } else {
                    plan.over_time(query, settings, ongoing)?;
                }
            }
            "FunnelsQuery" => {
                plan.unit = "%";
                match text(query, "/funnelsFilter/funnelVizType") {
                    "trends" => plan.over_time(query, settings, ongoing)?,
                    "time_to_convert" => {
                        return problem("insight", "This kind of funnel has no value to watch.");
                    }
                    _ => {
                        let step = match config.get("funnel_step") {
                            None | Some(Value::Null) => None,
                            Some(step) => match step.as_u64() {
                                Some(step) => Some(step as usize),
                                None => return problem("config", "funnel_step must be a number."),
                            },
                        };
                        let from_previous = text(config, "/metric") == "conversion_from_previous";
                        plan.shape = Shape::Steps {
                            step,
                            from_previous,
                        };
                    }
                }
            }
            _ => {
                let name = |field: &str| {
                    let name = config.get(field).and_then(Value::as_str);
                    name.filter(|name| !name.is_empty()).map(str::to_owned)
                };
                let rows = match text(config, "/evaluation") {
                    "" | "last_row" => Rows::Last,
                    "first_row" => Rows::First,
                    "any_row" => Rows::Any,
                    _ => {
                        return problem(
                            "config",
                            "evaluation must be last_row, first_row or any_row.",
                        );
                    }
                };
                plan.shape = Shape::Table {
                    rows,
                    column: name("column"),
                    label: name("label_column"),
                };
            }
        }
        let compares = plan.condition != Condition::Absolute || plan.detector.is_some();
        let single = match &plan.shape {
            Shape::Series => false,
            Shape::Table { rows, .. } => *rows == Rows::Any,
            Shape::Total | Shape::Steps { .. } => true,
        };
        if compares && single {
            let field = if plan.detector.is_some() {
                "detector_config"
            } else {
                "condition"
            };
            return problem(
                field,
                "The insight shows no values over time to compare with.",
            );
        }
        if settings.delay > 0 && (plan.shape != Shape::Series || plan.is_current) {
            return problem(
                "evaluation_delay_intervals",
                "A delay needs values over time, and leaves out the current period.",
            );
        }
        Ok(plan)
    }

    fn over_time(
        &mut self,
        query: &Value,
        settings: &Settings<'_>,
        ongoing: bool,
    ) -> Result<(), Problem> {
        let interval = match text(query, "/interval") {
            "" => "day",
            interval => interval,
        };
        self.interval = Some(interval.to_owned());
        let is_complete = flag(query, "/dateRange/excludeIncompletePeriods");
        if ongoing && is_complete {
            let text = "The insight leaves out the current period, so it cannot be checked.";
            return Err(("config", text.into()));
        }
        let only_lower = self.limits.is_some_and(|limits| limits.upper.is_none());
        if ongoing && self.detector.is_none() {
            // It would fire at the start of every period.
            if only_lower || self.condition == Condition::Decrease {
                let text = "The current period can only be checked for an upper limit.";
                return Err(("config", text.into()));
            }
        }
        self.is_current = ongoing;
        let delay = usize::try_from(settings.delay).unwrap_or(0);
        self.skipped = delay + usize::from(!ongoing && !is_complete);
        let values = match (&self.detector, self.condition) {
            (Some(detector), _) => detector.needs(),
            (None, Condition::Absolute) => 1,
            (None, _) => 2,
        };
        let unit = match interval {
            "minute" | "hour" | "second" => 'h',
            "week" => 'w',
            "month" => 'm',
            "quarter" => 'q',
            "year" => 'y',
            _ => 'd',
        };
        let count = values + self.skipped;
        self.filters = Some(json!({"date_from": format!("-{count}{unit}")}));
        Ok(())
    }

    /// The error is for the owner of the alert.
    pub fn evaluate(&self, answer: &QueryResponse) -> Result<Outcome, String> {
        let (mut series, is_empty) = self.extract(answer)?;
        for one in &mut series {
            one.label = cut(std::mem::take(&mut one.label), MAX_LABEL);
        }
        if let Some(detector) = self.detector {
            return Ok(self.detect(&detector, &series));
        }
        let Some(limits) = self.limits else {
            return Err("Set a lower or an upper limit.".into());
        };
        let mut outcome = Outcome {
            interval: self.interval.clone(),
            ..Outcome::default()
        };
        let mut texts = vec![];
        let mut rows = vec![];
        let mut value = None;
        for series in &series {
            let Some(calculated) = self.calculate(series, limits) else {
                continue;
            };
            value = Some(calculated);
            if let Some(text) = self.breach(series, limits, calculated) {
                texts.push(text);
                rows.push(json!({"label": series.label, "value": calculated}));
                outcome.value.get_or_insert(calculated);
            }
        }
        if texts.is_empty() {
            outcome.value = match is_empty {
                true => Some(0.0),
                false => value.filter(|_| series.len() == 1),
            };
            return Ok(outcome);
        }
        let count = texts.len();
        if count > MAX_BREACHES {
            texts.truncate(MAX_BREACHES);
            texts.push(format!("... and {} more", count - MAX_BREACHES));
        }
        rows.truncate(MAX_BREACHES);
        outcome.breaches = texts;
        outcome.metadata = Some(json!({"breaching_rows": rows, "breaching_row_count": count}));
        Ok(outcome)
    }

    fn calculate(&self, series: &Series, limits: Limits) -> Option<f64> {
        let (last, before) = series.points.split_last()?;
        let last = last.value?;
        if self.condition == Condition::Absolute {
            return Some(last);
        }
        let before = before.last()?.value?;
        let change = match self.condition {
            Condition::Decrease => before - last,
            _ => last - before,
        };
        Some(match limits.is_percentage {
            false => change,
            true if before == 0.0 && last == 0.0 => 0.0,
            true if before == 0.0 => f64::INFINITY.copysign(change),
            true => change / before,
        })
    }

    fn breach(&self, series: &Series, limits: Limits, value: f64) -> Option<String> {
        let show = |value: f64| match limits.is_percentage {
            true => format!("{}%", round(value * 100.0)),
            false => format!("{}{}", round(value), self.unit),
        };
        let verb = match self.condition {
            Condition::Absolute => "is",
            Condition::Increase => "increased",
            Condition::Decrease => "decreased",
        };
        let (side, limit) = match (limits.lower, limits.upper) {
            (Some(lower), _) if value < lower => ("less than lower", lower),
            (_, Some(upper)) if value > upper => ("more than upper", upper),
            _ => return None,
        };
        let context = match &self.interval {
            Some(interval) => {
                let which = if self.is_current {
                    "current"
                } else {
                    "previous"
                };
                format!(" ({}) for {which} {interval}", series.label)
            }
            None if series.label.is_empty() => String::new(),
            None => format!(" ({})", series.label),
        };
        let (value, limit) = (show(value), show(limit));
        Some(format!(
            "The insight value{context} ({value}) {verb} {side} threshold ({limit})"
        ))
    }

    fn detect(&self, detector: &Detector, series: &[Series]) -> Outcome {
        let mut outcome = Outcome {
            interval: self.interval.clone(),
            ..Outcome::default()
        };
        for one in series {
            let values: Vec<_> = one.points.iter().map(|p| p.value.unwrap_or(0.0)).collect();
            let Some(score) = detector.score(&values) else {
                continue;
            };
            let (value, last) = (values.last().copied(), values.len() - 1);
            let is_unusual = detector.is_unusual(score);
            if series.len() == 1 || (is_unusual && outcome.breaches.is_empty()) {
                outcome.value = value;
                outcome.scores = Some(vec![score]);
            }
            if !is_unusual || outcome.breaches.len() >= MAX_BREACHES {
                continue;
            }
            let shown = round(value.unwrap_or(0.0));
            let date = one.points[last].date.clone();
            let when = date
                .as_ref()
                .map(|date| format!(" on {date}"))
                .unwrap_or_default();
            outcome.breaches.push(format!(
                "The insight value ({}){when} ({shown}{}) is unusual (score {})",
                one.label,
                self.unit,
                round(score)
            ));
            if outcome.metadata.is_none() {
                outcome.triggered = Some((last, date));
                outcome.metadata = Some(json!({"label": one.label, "value": value}));
            }
        }
        outcome
    }

    /// How many values the first one that is judged needs before it.
    pub fn lead(&self) -> usize {
        self.detector
            .map_or(0, |detector| detector.needs().saturating_sub(1))
    }

    pub fn has_breakdown(&self) -> bool {
        self.has_breakdown
    }

    /// Scores of all values, for a look at the settings before they are saved.
    pub fn scores(&self, answer: &QueryResponse) -> Result<Vec<Scored>, String> {
        let Some(detector) = self.detector else {
            return Err("There are no settings for unusual values.".into());
        };
        let (series, _) = self.extract(answer)?;
        let score = |series: Series| {
            let values: Vec<_> = series
                .points
                .iter()
                .map(|p| p.value.unwrap_or(0.0))
                .collect();
            let scores: Vec<_> = (1..=values.len())
                .map(|end| detector.score(&values[..end]))
                .collect();
            let unusual = scores.iter().enumerate();
            let unusual = unusual.filter(|(_, s)| s.is_some_and(|s| detector.is_unusual(s)));
            Scored {
                label: cut(series.label, MAX_LABEL),
                triggered: unusual.map(|(index, _)| index).collect(),
                dates: series
                    .points
                    .into_iter()
                    .map(|p| p.date.unwrap_or_default())
                    .collect(),
                values,
                scores,
            }
        };
        Ok(series.into_iter().map(score).collect())
    }

    /// The values up to the one that is judged. And whether there was no result at all,
    /// which counts as zero.
    fn extract(&self, answer: &QueryResponse) -> Result<(Vec<Series>, bool), String> {
        let list = answer.results.as_array();
        let list = list.ok_or("The insight gave no result that can be compared.")?;
        if list.is_empty() {
            let zero = Point {
                date: None,
                value: Some(0.0),
            };
            let label = String::new();
            let points = vec![zero];
            return Ok((vec![Series { label, points }], true));
        }
        let mut series = match &self.shape {
            Shape::Table {
                rows,
                column,
                label,
            } => table(answer, list, rows, column.as_deref(), label.as_deref())?,
            Shape::Steps {
                step,
                from_previous,
            } => steps(list, *step, *from_previous)?,
            Shape::Series | Shape::Total => self.trends(list)?,
        };
        for one in &mut series {
            one.points
                .truncate(one.points.len().saturating_sub(self.skipped));
        }
        Ok((series, false))
    }

    fn trends(&self, list: &[Value]) -> Result<Vec<Series>, String> {
        // Those of the period before, in a comparison.
        let now: Vec<_> = list
            .iter()
            .filter(|one| text(one, "/compare_label") != "previous")
            .collect();
        let chosen = if self.has_breakdown || self.unit == "%" {
            now
        } else {
            let one = now.get(self.series).copied();
            vec![one.ok_or("The insight no longer has the series that the alert watches.")?]
        };
        chosen.into_iter().map(|one| self.trend(one)).collect()
    }

    fn trend(&self, one: &Value) -> Result<Series, String> {
        let label = match text(one, "/label") {
            "" => text(one, "/action/name"),
            label => label,
        };
        let points = if self.shape == Shape::Total {
            let value = one.get("aggregated_value").and_then(number);
            vec![Point { date: None, value }]
        } else {
            let data = one.get("data").and_then(Value::as_array);
            let data = data.ok_or("The insight no longer shows values over time.")?;
            let days = one.get("days").and_then(Value::as_array);
            let day = |index: usize| {
                let day = days.and_then(|days| days.get(index)?.as_str());
                day.map(str::to_owned)
            };
            let points = data.iter().enumerate().map(|(index, value)| Point {
                date: day(index),
                value: number(value),
            });
            points.collect()
        };
        Ok(Series {
            label: label.to_owned(),
            points,
        })
    }
}

fn limits(threshold: &Value) -> Result<Option<Limits>, Problem> {
    let wrong = |text: &str| ("threshold", text.to_owned());
    let config = threshold.get("configuration").unwrap_or(threshold);
    let bound = |name: &str| match config.pointer(&format!("/bounds/{name}")) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_f64()),
        Some(_) => Err(wrong("Limits must be numbers.")),
    };
    let (lower, upper) = (bound("lower")?, bound("upper")?);
    if lower.is_none() && upper.is_none() {
        return Ok(None);
    }
    if matches!((lower, upper), (Some(lower), Some(upper)) if lower > upper) {
        return Err(wrong("The lower limit must be below the upper one."));
    }
    let is_percentage = match text(config, "/type") {
        "absolute" => false,
        "percentage" => true,
        _ => return Err(wrong("The type must be absolute or percentage.")),
    };
    Ok(Some(Limits {
        is_percentage,
        lower,
        upper,
    }))
}

fn table(
    answer: &QueryResponse,
    list: &[Value],
    rows: &Rows,
    column: Option<&str>,
    label: Option<&str>,
) -> Result<Vec<Series>, String> {
    let names = answer.columns.as_deref().unwrap_or_default();
    let find = |name: &str| {
        let index = names.iter().position(|other| other == name);
        index.ok_or(format!("The query has no column `{name}`."))
    };
    let label = label.map(find).transpose()?;
    let column = match column {
        Some(name) => find(name)?,
        None => {
            let is_number = |index: &usize| {
                let mut values = list.iter().filter_map(|row| row.get(*index));
                let mut found = false;
                values.all(|value| {
                    found |= value.is_number();
                    value.is_number() || value.is_null()
                }) && found
            };
            let count = names.len().max(list[0].as_array().map_or(0, Vec::len));
            let numbers: Vec<_> = (0..count).filter(is_number).collect();
            match numbers[..] {
                [one] => one,
                [] => return Err("The query has no column with numbers.".into()),
                _ => return Err("Choose which column of the query to watch.".into()),
            }
        }
    };
    let text = |row: &Value| match label.and_then(|index| row.get(index)) {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    };
    let point = |row: &Value| Point {
        date: None,
        value: row.get(column).and_then(number),
    };
    Ok(match rows {
        Rows::Any => {
            let series = list.iter().map(|row| Series {
                label: text(row),
                points: vec![point(row)],
            });
            series.collect()
        }
        Rows::Last => vec![Series {
            label: list.last().map(text).unwrap_or_default(),
            points: list.iter().map(point).collect(),
        }],
        Rows::First => vec![Series {
            label: text(&list[0]),
            points: list.iter().rev().map(point).collect(),
        }],
    })
}

/// The part of people who got to a step, in percent. With a breakdown there is a list of
/// steps for each value.
fn steps(list: &[Value], step: Option<usize>, from_previous: bool) -> Result<Vec<Series>, String> {
    let one = |steps: &[Value]| {
        let last = steps.len().saturating_sub(1);
        let step = step.unwrap_or(last);
        let found = steps.get(step);
        let found = found.ok_or("The funnel no longer has the step that the alert watches.")?;
        let base = if from_previous {
            step.saturating_sub(1)
        } else {
            0
        };
        let count = |step: &Value| step.get("count").and_then(number).unwrap_or(0.0);
        let all = count(&steps[base]);
        let part = if all == 0.0 {
            0.0
        } else {
            count(found) / all * 100.0
        };
        let mut label = match text(found, "/custom_name") {
            "" => text(found, "/name").to_owned(),
            name => name.to_owned(),
        };
        let breakdown = match found.get("breakdown_value").or(found.get("breakdown")) {
            Some(Value::String(value)) => value.clone(),
            Some(Value::Array(values)) => {
                let values = values
                    .iter()
                    .map(|v| v.as_str().map_or(v.to_string(), str::to_owned));
                values.collect::<Vec<_>>().join(", ")
            }
            _ => String::new(),
        };
        if !breakdown.is_empty() {
            label = format!("{label}, {breakdown}");
        }
        let value = Some(part);
        Ok(Series {
            label,
            points: vec![Point { date: None, value }],
        })
    };
    if list[0].is_array() {
        list.iter()
            .filter_map(Value::as_array)
            .filter(|steps| !steps.is_empty())
            .map(|steps| one(steps))
            .collect()
    } else {
        Ok(vec![one(list)?])
    }
}

/// For people: at most four digits after the point.
pub fn round(value: f64) -> String {
    if !value.is_finite() {
        return if value > 0.0 { "∞" } else { "-∞" }.into();
    }
    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

struct Point {
    date: Option<String>,
    value: Option<f64>,
}

struct Series {
    label: String,
    points: Vec<Point>,
}

pub struct Scored {
    pub label: String,
    pub values: Vec<f64>,
    pub dates: Vec<String>,
    pub scores: Vec<Option<f64>>,
    pub triggered: Vec<usize>,
}

impl Scored {
    /// Without the first values.
    pub fn after(mut self, count: usize) -> Self {
        let count = count.min(self.values.len());
        self.values.drain(..count);
        self.dates.drain(..count);
        self.scores.drain(..count);
        let later = self.triggered.iter().filter_map(|at| at.checked_sub(count));
        self.triggered = later.collect();
        self
    }
}

/// The alert fires if there are any breaches.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub value: Option<f64>,
    pub breaches: Vec<String>,
    pub metadata: Option<Value>,
    pub interval: Option<String>,
    pub scores: Option<Vec<f64>>,
    /// Place and date of the unusual value.
    pub triggered: Option<(usize, Option<String>)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(results: Value, columns: &[&str]) -> QueryResponse {
        QueryResponse {
            results,
            columns: Some(columns.iter().map(|&name| name.to_owned()).collect()),
            types: None,
            has_more: false,
            is_cached: false,
            calculated_at: chrono::Utc::now(),
            more: Default::default(),
        }
    }

    struct Case {
        query: Value,
        condition: &'static str,
        threshold: Value,
        config: Value,
        detector: Value,
        delay: i32,
    }

    impl Case {
        fn new(
            query: Value,
            condition: &'static str,
            kind: &str,
            lower: Value,
            upper: Value,
        ) -> Self {
            Self {
                query,
                condition,
                threshold: json!({"configuration":
                    {"type": kind, "bounds": {"lower": lower, "upper": upper}}}),
                config: Value::Null,
                detector: Value::Null,
                delay: 0,
            }
        }

        fn plan(&self) -> Result<Plan, Problem> {
            fn given(value: &Value) -> Option<&Value> {
                Some(value).filter(|value| !value.is_null())
            }
            Plan::new(&Settings {
                query: &self.query,
                condition: &json!({"type": self.condition}),
                threshold: given(&self.threshold),
                config: given(&self.config),
                detector: given(&self.detector),
                delay: self.delay,
            })
        }

        fn run(&self, answer: &QueryResponse) -> Outcome {
            self.plan().unwrap().evaluate(answer).unwrap()
        }
    }

    fn trends() -> Value {
        json!({"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "interval": "day"}})
    }

    fn series(label: &str, data: &[i64]) -> Value {
        let days: Vec<_> = (1..=data.len())
            .map(|day| format!("2026-12-{day:02}"))
            .collect();
        json!({"label": label, "data": data, "days": days})
    }

    #[test]
    fn the_last_complete_period_counts() {
        let result = answer(json!([series("Views", &[5, 20, 90])]), &[]);
        let case = Case::new(trends(), "absolute_value", "absolute", json!(10), json!(15));
        let outcome = case.run(&result);
        assert_eq!(outcome.value, Some(20.0));
        assert_eq!(
            outcome.breaches,
            ["The insight value (Views) for previous day (20) is more than upper threshold (15)"]
        );
        assert_eq!(
            case.plan().unwrap().filters,
            Some(json!({"date_from": "-2d"}))
        );
        let config = json!({"type": "TrendsAlertConfig", "check_ongoing_interval": true});
        let ongoing = Case { config, ..case };
        assert_eq!(ongoing.run(&result).value, Some(90.0));
        let delay = 1;
        let case = Case::new(trends(), "absolute_value", "absolute", json!(1), json!(15));
        let late = Case { delay, ..case };
        let outcome = late.run(&result);
        assert_eq!((outcome.value, outcome.breaches.len()), (Some(5.0), 0));
    }

    #[test]
    fn changes_are_compared_with_the_period_before() {
        let result = answer(json!([series("Views", &[100, 150, 1])]), &[]);
        for (condition, kind, upper, value, fires) in [
            ("relative_increase", "percentage", 0.4, 0.5, true),
            ("relative_increase", "percentage", 0.6, 0.5, false),
            ("relative_increase", "absolute", 49.0, 50.0, true),
            ("relative_decrease", "percentage", 0.1, -0.5, false),
        ] {
            let case = Case::new(trends(), condition, kind, Value::Null, json!(upper));
            let outcome = case.run(&result);
            assert_eq!(outcome.value, Some(value), "{condition} {kind}");
            assert_eq!(!outcome.breaches.is_empty(), fires, "{condition} {kind}");
        }
        let from_nothing = answer(json!([series("Views", &[0, 3, 0])]), &[]);
        let case = Case::new(
            trends(),
            "relative_increase",
            "percentage",
            Value::Null,
            json!(9),
        );
        assert!(case.run(&from_nothing).breaches[0].contains("∞"));
        // One value has nothing to be compared with.
        let short = answer(json!([series("Views", &[3, 3])]), &[]);
        assert_eq!(
            case.run(&short),
            Outcome {
                interval: Some("day".into()),
                ..Outcome::default()
            }
        );
    }

    #[test]
    fn breakdowns_fire_for_any_value() {
        let mut query = trends();
        query["source"]["breakdownFilter"] = json!({"breakdown": "$browser"});
        let many: Vec<_> = (0..8).map(|n| series(&format!("B{n}"), &[n, 0])).collect();
        let case = Case::new(query, "absolute_value", "absolute", Value::Null, json!(0));
        let outcome = case.run(&answer(json!(many), &[]));
        assert_eq!(outcome.value, Some(1.0));
        assert_eq!(outcome.breaches.len(), 6);
        assert_eq!(outcome.breaches[5], "... and 2 more");
        assert_eq!(outcome.metadata.unwrap()["breaching_row_count"], 7);
        let long = answer(json!([series(&"é".repeat(9000), &[5, 0])]), &[]);
        let kept = case.run(&long).metadata.unwrap()["breaching_rows"][0]["label"].clone();
        assert_eq!(kept.as_str().unwrap().chars().count(), MAX_LABEL + 1);
    }

    #[test]
    fn no_data_is_zero() {
        let case = Case::new(
            trends(),
            "absolute_value",
            "absolute",
            json!(1),
            Value::Null,
        );
        let outcome = case.run(&answer(json!([]), &[]));
        assert_eq!((outcome.value, outcome.breaches.len()), (Some(0.0), 1));
    }

    #[test]
    fn totals_and_series() {
        let mut query = trends();
        query["source"]["trendsFilter"] = json!({"display": "BoldNumber"});
        let mut case = Case::new(query, "absolute_value", "absolute", Value::Null, json!(5));
        case.config = json!({"type": "TrendsAlertConfig", "series_index": 1});
        let result =
            json!([{"label": "a", "aggregated_value": 9}, {"label": "b", "aggregated_value": 4}]);
        let outcome = case.run(&answer(result, &[]));
        assert_eq!((outcome.value, outcome.breaches.len()), (Some(4.0), 0));
        let gone = case
            .plan()
            .unwrap()
            .evaluate(&answer(json!([{"aggregated_value": 1}]), &[]));
        assert!(gone.unwrap_err().contains("no longer has the series"));
        case.condition = "relative_increase";
        assert_eq!(case.plan().unwrap_err().0, "condition");
    }

    #[test]
    fn rows_of_sql() {
        let query = json!({"kind": "DataVisualizationNode",
            "source": {"kind": "HogQLQuery", "query": "SELECT 1"}});
        let result = answer(json!([["a", 1], ["b", 7], ["c", 3]]), &["name", "total"]);
        let mut case = Case::new(query, "absolute_value", "absolute", Value::Null, json!(2));
        assert_eq!(case.run(&result).value, Some(3.0));
        for (rows, value, count) in [("first_row", 1.0, 0), ("any_row", 7.0, 2)] {
            case.config = json!({"type": "HogQLAlertConfig", "evaluation": rows,
                "column": "total", "label_column": "name"});
            let outcome = case.run(&result);
            assert_eq!(outcome.breaches.len(), count, "{rows}");
            if count > 0 {
                assert_eq!(outcome.value, Some(value));
                assert_eq!(
                    outcome.breaches[0],
                    "The insight value (b) (7) is more than upper threshold (2)"
                );
            }
        }
        case.config = json!({"type": "HogQLAlertConfig", "column": "x"});
        assert!(case.plan().unwrap().evaluate(&result).is_err());
        case.config = Value::Null;
        let two = answer(json!([[1, 2]]), &["a", "b"]);
        assert!(case.plan().unwrap().evaluate(&two).is_err());
    }

    #[test]
    fn steps_of_funnels() {
        let query = json!({"kind": "FunnelsQuery"});
        let steps = json!([{"name": "a", "count": 200}, {"name": "b", "count": 50},
            {"name": "c", "count": 10}]);
        let mut case = Case::new(query, "absolute_value", "absolute", json!(6), Value::Null);
        let outcome = case.run(&answer(steps.clone(), &[]));
        assert_eq!(
            outcome.breaches,
            ["The insight value (c) (5%) is less than lower threshold (6%)"]
        );
        case.config = json!({"type": "FunnelsAlertConfig", "funnel_step": 2,
            "metric": "conversion_from_previous"});
        assert_eq!(case.run(&answer(json!([steps]), &[])).value, Some(20.0));
    }

    #[test]
    fn unusual_values() {
        let mut data: Vec<i64> = (0..40).map(|n| 100 + n * 7 % 11).collect();
        data.extend([900, 3]);
        let case = Case {
            detector: json!({"type": "zscore"}),
            threshold: Value::Null,
            ..Case::new(
                trends(),
                "absolute_value",
                "absolute",
                Value::Null,
                Value::Null,
            )
        };
        assert_eq!(
            case.plan().unwrap().filters,
            Some(json!({"date_from": "-32d"}))
        );
        let result = answer(json!([series("Views", &data)]), &[]);
        let outcome = case.run(&result);
        assert_eq!(outcome.value, Some(900.0));
        assert_eq!(outcome.triggered, Some((40, Some("2026-12-41".into()))));
        assert_eq!(outcome.breaches.len(), 1);
        let scored = case.plan().unwrap().scores(&result).unwrap();
        // As in PostHog, also those that are as far away as the furthest before them.
        assert_eq!(scored[0].triggered, [33, 36, 40]);
        assert_eq!(scored[0].scores.len(), 41);
    }

    #[test]
    fn settings_that_cannot_work() {
        let case =
            |condition, kind, lower, upper| Case::new(trends(), condition, kind, lower, upper);
        let none = Value::Null;
        for (case, field) in [
            (
                case("other", "absolute", none.clone(), json!(1)),
                "condition",
            ),
            (
                case("absolute_value", "absolute", none.clone(), none.clone()),
                "threshold",
            ),
            (
                case("absolute_value", "absolute", json!(3), json!(1)),
                "threshold",
            ),
            (
                case("absolute_value", "absolute", none.clone(), json!("1")),
                "threshold",
            ),
            (
                case("absolute_value", "percentage", none.clone(), json!(1)),
                "threshold",
            ),
            (
                Case::new(
                    json!({"kind": "PathsQuery"}),
                    "absolute_value",
                    "absolute",
                    none.clone(),
                    json!(1),
                ),
                "insight",
            ),
            (
                Case {
                    config: json!({"type": "HogQLAlertConfig"}),
                    ..case("absolute_value", "absolute", none.clone(), json!(1))
                },
                "config",
            ),
            (
                Case {
                    config: json!({"type": "TrendsAlertConfig", "check_ongoing_interval": true}),
                    ..case("absolute_value", "absolute", json!(1), none.clone())
                },
                "config",
            ),
            (
                Case {
                    config: json!({"type": "TrendsAlertConfig", "check_ongoing_interval": true}),
                    delay: 2,
                    ..case("absolute_value", "absolute", none.clone(), json!(1))
                },
                "evaluation_delay_intervals",
            ),
            (
                Case {
                    detector: json!({"type": "llm"}),
                    ..case("absolute_value", "absolute", none.clone(), json!(1))
                },
                "detector_config",
            ),
        ] {
            assert_eq!(case.plan().unwrap_err().0, field, "{}", case.query);
        }
    }
}
