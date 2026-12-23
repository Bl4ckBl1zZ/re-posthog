//! Trends: numbers over time, for each series and each value of a breakdown.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use chrono::Duration;
use futures::stream::{self, StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use serde_json::{Value, json};

use super::breakdown::{Breakdown, BreakdownInput, Kind, NONE, OTHER, is_other, written};
use super::formula::Formula;
use super::nodes::Node;
use super::range::{DateInput, Interval, Range};
use super::{Insight, Made, bad, hogql, json_number, number, read, resolved};
use crate::filters::wrong;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct TrendsQuery {
    pub series: Vec<Node>,
    pub interval: Option<Interval>,
    pub date_range: Option<DateInput>,
    pub properties: Value,
    pub filter_test_accounts: Option<bool>,
    trends_filter: Option<TrendsFilter>,
    pub breakdown_filter: Option<BreakdownInput>,
    pub compare_filter: Option<CompareInput>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrendsFilter {
    display: Option<String>,
    smoothing_intervals: Option<usize>,
    formula: Option<String>,
    formulas: Option<Vec<String>>,
    formula_nodes: Option<Vec<FormulaNode>>,
    metric_show_change: Option<bool>,
    metric_summary: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct FormulaNode {
    formula: String,
    custom_name: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct CompareInput {
    pub compare: Option<bool>,
    pub compare_to: Option<String>,
}

/// Displays that show one number for the whole range.
const TOTALS: [&str; 7] = [
    "BoldNumber",
    "ActionsPie",
    "ActionsDonut",
    "ActionsProportionBar",
    "ActionsBarValue",
    "ActionsTable",
    "WorldMap",
];

/// The time of the first day in the past that an actor counts for, in days.
const WEEK: i64 = 7;
const MONTH: i64 = 30;

/// Sessions have these numbers.
const SESSION_NUMBERS: [&str; 6] = [
    "$session_duration",
    "$pageview_count",
    "$screen_count",
    "$autocapture_count",
    "$num_uniq_urls",
    "$is_bounce",
];

/// One query: a series in one of the ranges, maybe for one cohort.
#[derive(Clone)]
pub(super) struct Job<'q> {
    pub node: &'q Node,
    pub order: usize,
    pub range: Range,
    pub is_previous: bool,
    pub cohort: Option<i64>,
}

/// How to make one number out of the events of a series.
enum Measure {
    Events(Expr),
    /// Actors who were active in this many days.
    Active(i64),
    /// Actors who did it for the first time. `true`: for the first time in this way.
    First(bool),
    /// About the number of events of each actor.
    PerActor(Expr),
    /// About one number of each session.
    Session(String, Expr),
}

/// The number of a series that is about a property.
pub(super) enum Amount {
    Event(Expr),
    /// The name of a number of the session.
    Session(String),
}

/// One line of the result.
#[derive(Clone)]
struct Item {
    order: usize,
    label: String,
    custom_name: Option<String>,
    breakdown: Option<Value>,
    compare: Option<&'static str>,
    axis: Arc<Axis>,
    data: Vec<f64>,
    count: f64,
    total: Option<f64>,
    events: Option<(f64, Option<f64>)>,
    /// The result of a formula. `Some(true)`: the first series has no such value.
    formula: Option<bool>,
}

struct Axis {
    days: Vec<String>,
    labels: Vec<String>,
}

/// The values that get a line of their own in all series of a formula.
struct Top {
    values: Vec<Vec<String>>,
    counts: HashMap<Vec<String>, f64>,
    other_values: f64,
    other_events: f64,
}

/// The values of a breakdown, joined to one text.
const SEPARATOR: &str = "\u{1}";

struct Lines {
    made: Made,
    /// By the values of the breakdown, and then one for each bucket or one in all.
    lines: Vec<(Vec<String>, Vec<f64>)>,
}

pub(super) fn is_group_math(node: &Node) -> bool {
    let math = node.math();
    let with_groups = ["dau", "weekly_active", "monthly_active", "unique_group"];
    node.math_group_type_index.is_some()
        && (with_groups.contains(&math) || math.ends_with("_for_group"))
}

fn scaled(node: &Node, value: Expr) -> Expr {
    match node.math_multiplier {
        Some(factor) => {
            let value = call("toFloat", [value]);
            arithmetic(crate::hogql::ast::ArithmeticOp::Mul, value, factor)
        }
        None => value,
    }
}

/// The number of a list of values, never NULL.
fn aggregate(math: &str, value: Expr) -> Option<Expr> {
    let value = call("toFloat", [value]);
    let quantile = |level: f64, value| call_with("quantile", [level.into()], [value]);
    let result = match math {
        "avg" | "sum" | "min" | "max" => call(math, [value]),
        "median" => quantile(0.5, value),
        "p75" => quantile(0.75, value),
        "p90" => quantile(0.9, value),
        "p95" => quantile(0.95, value),
        "p99" => quantile(0.99, value),
        _ => return None,
    };
    Some(call("ifNull", [result, 0i64.into()]))
}

/// The session as a number: its id is a text of 36 letters, and millions of them do not fit
/// into the memory of a query. Two of ten million sessions have the same number with a
/// chance of 1 to 300,000. The table of sessions has the same key.
fn session_number() -> Expr {
    call("cityHash64", [field(["$session_id"])])
}

impl TrendsQuery {
    pub fn read(node: &Value) -> Result<Self, ApiError> {
        let mut query: Self = read(node)?;
        if query.series.is_empty() {
            return Err(bad("The insight needs at least one series."));
        }
        if query.series.len() > 26 {
            return Err(bad("An insight can have at most 26 series."));
        }
        let interval = query.interval.unwrap_or_default();
        for node in &mut query.series {
            let days = match node.math() {
                "weekly_active" => Interval::Week,
                "monthly_active" => Interval::Month,
                _ => continue,
            };
            // Who was active in the week before the end of a week is who was active in it.
            if interval >= days {
                node.math = Some("dau".to_owned());
            }
        }
        Ok(query)
    }

    fn filter(&self) -> TrendsFilter {
        self.trends_filter.clone().unwrap_or_default()
    }

    fn display(&self) -> &str {
        let display = self
            .trends_filter
            .as_ref()
            .and_then(|f| f.display.as_deref());
        display.unwrap_or("ActionsLineGraph")
    }

    pub fn is_total(&self) -> bool {
        TOTALS.contains(&self.display())
    }

    fn formulas(&self) -> Vec<FormulaNode> {
        let filter = self.filter();
        let plain = |formula: String| FormulaNode {
            formula,
            custom_name: None,
        };
        let nodes = filter.formula_nodes.unwrap_or_default();
        let texts = filter.formulas.unwrap_or_default();
        let mut found = match (nodes.is_empty(), texts.is_empty()) {
            (false, _) => nodes,
            (_, false) => texts.into_iter().map(plain).collect(),
            _ => filter.formula.into_iter().map(plain).collect(),
        };
        found.retain(|node| !node.formula.trim().is_empty());
        found
    }

    pub fn has_formulas(&self) -> bool {
        !self.formulas().is_empty()
    }

    fn compares(&self) -> bool {
        if self.date_range.as_ref().is_some_and(DateInput::is_all) {
            return false;
        }
        let filter = self.filter();
        let is_metric = self.display() == "Metric"
            && filter.metric_show_change != Some(false)
            && filter.metric_summary.as_deref() != Some("latest");
        is_metric || self.compare_filter.as_ref().and_then(|f| f.compare) == Some(true)
    }

    /// Sums of the days are not the number of the whole range.
    fn needs_range_total(&self) -> bool {
        let filter = self.filter();
        let additive = ["total", "sum"];
        let adds_up =
            |node: &Node| additive.contains(&node.math()) || node.math().starts_with("first_");
        self.display() == "Metric"
            && matches!(filter.metric_summary.as_deref(), None | Some("total"))
            && (!self.formulas().is_empty() || !self.series.iter().all(adds_up))
    }
}

impl Insight<'_> {
    pub async fn trends(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        let query = TrendsQuery::read(node)?;
        match query.display() {
            "BoxPlot" => return self.box_plot(&query).await,
            "CalendarHeatmap" => return self.calendar(node, false).await,
            _ => {}
        }
        let is_slope = query.display() == "SlopeGraph";
        let total = query.is_total();
        let (mut range, previous) = self.trends_ranges(&query).await?;
        if is_slope {
            // Who was active needs the days between them too.
            let actives = [Some("weekly_active"), Some("monthly_active")];
            let mut series = node["series"].as_array().into_iter().flatten();
            range.only_ends = !series.any(|one| actives.contains(&one["math"].as_str()));
        }
        let compares = !is_slope && query.compares();
        let ranges = match compares {
            true => vec![(false, range.clone()), (true, previous.clone())],
            false => vec![(false, range.clone())],
        };
        let (mut items, mut made) = self.trends_items(&query, &ranges, total).await?;
        if query.needs_range_total() {
            let (totals, more) = self.trends_items(&query, &ranges, true).await?;
            made = Made::all([made, more]);
            for item in &mut items {
                let same = |other: &&Item| {
                    other.order == item.order
                        && other.compare == item.compare
                        && other.breakdown == item.breakdown
                };
                if let Some(total) = totals.iter().find(same).and_then(|other| other.total) {
                    item.count = total;
                }
            }
        }
        let has_other = |item: &Item| item.breakdown.as_ref().is_some_and(is_other);
        let has_more = items.iter().any(has_other);
        let filter = query.breakdown_filter.as_ref();
        let breakdown = Breakdown::new(filter, self.target, None).map_err(hogql)?;
        if breakdown.is_some_and(|breakdown| breakdown.hides_other) {
            items.retain(|item| !has_other(item));
        }
        let ends_now = {
            let last = range.align(range.to);
            let now = range
                .clock
                .now
                .with_timezone(&range.clock.timezone)
                .naive_local();
            last <= now && now < range.interval.shift(last, 1)
        };
        let results = items.into_iter().map(|item| {
            let mut value = item.json();
            if is_slope {
                for name in ["data", "days", "labels"] {
                    if let Some(list) = value[name].as_array_mut()
                        && list.len() > 2
                    {
                        list.drain(1..list.len() - 1);
                    }
                }
                value["incomplete_end"] = ends_now.into();
            }
            value
        });
        let mut response = made.response(results.collect());
        response.has_more = has_more;
        let more = &mut response.more;
        more.insert("resolved_date_range".into(), resolved(&range));
        if compares {
            more.insert("resolved_compare_date_range".into(), resolved(&previous));
        }
        Ok(response)
    }

    /// The range, and the one to compare it with.
    pub(super) async fn trends_ranges(
        &self,
        query: &TrendsQuery,
    ) -> Result<(Range, Range), ApiError> {
        let interval = match query.is_total() {
            true => Interval::Day,
            false => query.interval.unwrap_or_default(),
        };
        let input = query.date_range.clone().unwrap_or_default();
        let range = self.range(&input, interval, &query.series).await?;
        let compare = query.compare_filter.as_ref();
        let to = compare.and_then(|filter| filter.compare_to.as_deref());
        let friendly = self.setting("human_friendly_comparison_periods") == &Value::Bool(true);
        let previous = range.compared(&input, to, friendly, true).map_err(bad)?;
        Ok((range, previous))
    }

    async fn trends_items(
        &self,
        query: &TrendsQuery,
        ranges: &[(bool, Range)],
        total: bool,
    ) -> Result<(Vec<Item>, Made), ApiError> {
        let formulas = query.formulas();
        let limit = (query.display() == "WorldMap").then_some(250);
        let filter = query.breakdown_filter.as_ref();
        let breakdown = Breakdown::new(filter, self.target, limit).map_err(hogql)?;
        let cohorts: Vec<Option<i64>> = match breakdown.as_ref().map(|b| &b.kind) {
            Some(Kind::Cohorts(ids)) => ids.iter().copied().map(Some).collect(),
            _ => vec![None],
        };
        let mut jobs = vec![];
        for (is_previous, range) in ranges {
            for cohort in &cohorts {
                for (order, node) in query.series.iter().enumerate() {
                    jobs.push(Job {
                        node,
                        order,
                        range: range.clone(),
                        is_previous: *is_previous,
                        cohort: *cohort,
                    });
                }
            }
        }
        if jobs.len() > 200 {
            return Err(bad("The insight has too many series. Remove some."));
        }
        // A value must not be a line of one series and a part of "Other" in the next.
        let shares = !formulas.is_empty()
            && query.series.len() > 1
            && breakdown.as_ref().is_some_and(|breakdown| {
                let parts = breakdown.parts();
                !parts.is_empty() && parts.iter().all(|part| part.bins.is_none())
            });
        let mut tops = vec![];
        if let (true, Some(breakdown)) = (shares, &breakdown) {
            for (_, range) in ranges {
                tops.push(self.top_values(query, breakdown, range).await?);
            }
        }
        let mut done = vec![];
        for job in jobs {
            let top = tops.get(usize::from(job.is_previous));
            done.push(self.trends_job(query, job, breakdown.as_ref(), top, total));
        }
        let done: Vec<_> = stream::iter(done).buffered(4).try_collect().await?;

        let axes = ranges.iter().map(|(_, range)| {
            let buckets = range.buckets().map_err(bad)?;
            Ok::<_, ApiError>(Arc::new(Axis {
                days: buckets.iter().map(|bucket| range.day(bucket)).collect(),
                labels: buckets.iter().map(|bucket| range.label(bucket)).collect(),
            }))
        });
        let axes: Vec<_> = axes.collect::<Result<_, _>>()?;
        let made = Made::all(done.iter().map(|(_, lines)| lines.made));
        let has_all = cohorts.contains(&Some(0)) || cohorts.len() == 1;
        let compares = ranges.len() > 1;
        // With all users beside cohorts, PostHog asks for each on its own, and then names the
        // event also when there is only one series.
        let names_event =
            query.series.len() > 1 || (cohorts.len() > 1 && cohorts.contains(&Some(0)));
        let mut series: Vec<Vec<Item>> = vec![];
        for (job, lines) in done {
            if !job.node.exists(self.target) {
                series.push(vec![]);
                continue;
            }
            let name = job.node.event_name(self.target);
            let name = name.unwrap_or_else(|| "All events".to_owned());
            let axis = &axes[usize::from(job.is_previous)];
            let top = tops.get(usize::from(job.is_previous));
            let items = lines.lines.into_iter().map(|(values, data)| {
                let mut label = name.clone();
                let mut value = None;
                if let Some(breakdown) = &breakdown {
                    let own = breakdown.label(&values, self.target);
                    label = match names_event {
                        true => format!("{label} - {own}"),
                        false => own,
                    };
                    value = Some(breakdown.result(&values));
                }
                let is_other = values.iter().any(|value| value == OTHER);
                let events = top.map(|top| match is_other {
                    true => (top.other_events, Some(top.other_values)),
                    false => (top.counts.get(&values).copied().unwrap_or(0.0), None),
                });
                let cumulative = query.display() == "ActionsLineGraphCumulative";
                let count = match cumulative {
                    true => data.last().copied().unwrap_or(0.0),
                    false => data.iter().sum(),
                };
                Item {
                    order: job.order,
                    label,
                    custom_name: job.node.given_name(self.target),
                    breakdown: value,
                    compare: compares.then_some(match job.is_previous {
                        true => "previous",
                        false => "current",
                    }),
                    axis: axis.clone(),
                    count: if total { 0.0 } else { count },
                    total: total.then(|| data.first().copied().unwrap_or(0.0)),
                    data: if total { vec![] } else { data },
                    events,
                    formula: None,
                }
            });
            series.push(items.collect());
        }
        if !formulas.is_empty() {
            return Ok((
                calculate(&formulas, series, query, ranges.len(), !has_all)?,
                made,
            ));
        }
        // Several cohorts are the values of one series, sorted like others.
        if !has_all && cohorts.len() > 1 {
            let count = query.series.len();
            let mut merged: Vec<Vec<Item>> = vec![];
            for part in series.chunks_mut(count * cohorts.len()) {
                for order in 0..count {
                    let mut own: Vec<Item> = part
                        .iter_mut()
                        .skip(order)
                        .step_by(count)
                        .flat_map(std::mem::take)
                        .collect();
                    own.sort_by(|a, b| b.size().total_cmp(&a.size()));
                    merged.push(own);
                }
            }
            series = merged;
        }
        Ok((series.into_iter().flatten().collect(), made))
    }

    async fn trends_job<'q>(
        &self,
        query: &TrendsQuery,
        job: Job<'q>,
        breakdown: Option<&Breakdown>,
        top: Option<&Top>,
        total: bool,
    ) -> Result<(Job<'q>, Lines), ApiError> {
        let lines = self
            .trends_lines(query, &job, breakdown, top, total)
            .await?;
        Ok((job, lines))
    }

    /// The values with the most events in all series together.
    async fn top_values(
        &self,
        query: &TrendsQuery,
        breakdown: &Breakdown,
        range: &Range,
    ) -> Result<Top, ApiError> {
        let counts = |node: &Node| {
            let mut node = node.clone();
            let mut range = range.clone();
            // Their events count for later days too.
            let days = match node.math() {
                "weekly_active" => WEEK,
                "monthly_active" => MONTH,
                _ => 0,
            };
            if days > 0 && query.is_total() {
                range.from = range.to;
                range.is_widened = false;
            }
            range.from -= Duration::days(days);
            let has_group = is_group_math(&node).then_some(node.math_group_type_index);
            node.math = Some("total".to_owned());
            let job = Job {
                node: &node,
                order: 0,
                range,
                is_previous: false,
                cohort: None,
            };
            let mut all = self.trends_conditions(query, &job)?;
            if let Some(Some(index)) = has_group {
                all.push(compare(CompareOp::NotEq, self.actor(Some(index)), ""));
            }
            all.extend(job.range.conditions(&field(["timestamp"])));
            let columns = [breakdown.values().named("b"), call("count", []).named("n")];
            let query = select(columns).from("events").filter(and(all));
            Ok(query.group_by([field(["b"])]).build())
        };
        let made = || -> Result<Query, Error> {
            let queries: Result<Vec<_>, Error> = query.series.iter().map(counts).collect();
            let sums = select([
                field(["b"]).named("b"),
                call("sum", [field(["n"])]).named("total"),
            ])
            .from_query(union_all(queries?), "counts")
            .group_by([field(["b"])]);
            let ranked = select([
                field(["b"]).named("b"),
                field(["total"]).named("total"),
                expr_template("count() OVER ()", &[])?.named("values_count"),
                expr_template("sum(total) OVER ()", &[])?.named("events"),
            ]);
            let is_none = call("has", [field(["b"]), NONE.into()]);
            Ok(ranked
                .from_query(sums.build(), "sums")
                .order_by(is_none, Order::Asc)
                .order_by(field(["total"]), Order::Desc)
                .order_by(field(["b"]), Order::Asc)
                .limit(u32::try_from(breakdown.limit).unwrap_or(u32::MAX))
                .build())
        };
        let answer = self.run(&made().map_err(hogql)?, self.age(range)).await?;
        let rows = &answer.rows.rows;
        let counts: Vec<_> = rows
            .iter()
            .map(|row| (texts(row.first()), number(row.get(1))))
            .collect();
        let events = number(rows.first().and_then(|row| row.get(3)));
        let shown: f64 = counts.iter().map(|(_, count)| count).sum();
        Ok(Top {
            values: counts.iter().map(|(values, _)| values.clone()).collect(),
            other_values: number(rows.first().and_then(|row| row.get(2))) - counts.len() as f64,
            other_events: events - shown,
            counts: counts.into_iter().collect(),
        })
    }

    /// Everything that an event must meet, except its time.
    pub(super) fn trends_conditions(
        &self,
        query: &TrendsQuery,
        job: &Job<'_>,
    ) -> Result<Vec<Expr>, Error> {
        let mut all: Vec<Expr> = job.node.which(self.target)?.into_iter().collect();
        all.extend(self.narrowing(query, job)?);
        Ok(all)
    }

    /// The conditions besides the event itself.
    pub(super) fn narrowing(&self, query: &TrendsQuery, job: &Job<'_>) -> Result<Vec<Expr>, Error> {
        let mut all = self.shared_filters(&query.properties, query.filter_test_accounts)?;
        all.extend(job.node.filters(self.target)?);
        if is_group_math(job.node) {
            let group = self.actor(job.node.math_group_type_index);
            all.push(compare(CompareOp::NotEq, group, ""));
        }
        if let Some(id) = job.cohort.filter(|id| *id != 0) {
            all.push(compare(CompareOp::InCohort, field(["person_id"]), id));
        }
        Ok(all)
    }

    pub(super) fn trends_actor(&self, node: &Node) -> Expr {
        self.actor(
            is_group_math(node)
                .then_some(node.math_group_type_index)
                .flatten(),
        )
    }

    /// The property to calculate with, multiplied and converted as the series says.
    pub(super) fn amount(&self, node: &Node) -> Result<Amount, Error> {
        let property = node.math_property.as_deref().unwrap_or_default();
        let kind = node.math_property_type.as_deref().unwrap_or_default();
        if property == "$session_duration" || kind == "session_properties" {
            return match SESSION_NUMBERS.contains(&property) {
                true => Ok(Amount::Session(property.to_owned())),
                false => Err(wrong(format!("Sessions have no number `{property}`."))),
            };
        }
        let value = match kind {
            "person_properties" => field(["person", "properties", property]),
            _ if property == "$time" => call("toUnixTimestamp", [field(["properties", "$time"])]),
            "" | "event_properties" | "numerical_event_properties" => {
                field(["properties", property])
            }
            other => {
                return Err(wrong(format!(
                    "Properties of kind `{other}` are not supported."
                )));
            }
        };
        let value = scaled(node, value);
        let from = &node.math_property_revenue_currency;
        if crate::filters::is_empty(from) {
            return Ok(Amount::Event(value));
        }
        let from: Expr = match (from["static"].as_str(), from["property"].as_str()) {
            (Some(currency), _) => currency.into(),
            (None, property) => field(["properties", property.unwrap_or("$revenue")]),
        };
        let to = self.setting("base_currency").as_str().unwrap_or("USD");
        let args = [from, to.into(), value, field(["timestamp"])];
        Ok(Amount::Event(call("convertCurrency", args)))
    }

    fn measure(&self, node: &Node) -> Result<Measure, Error> {
        let math = node.math();
        let actor = self.trends_actor(node);
        let unique = |value| Ok(Measure::Events(call("uniqExact", [value])));
        match math {
            "total" => return Ok(Measure::Events(call("count", []))),
            "dau" => return unique(actor),
            "weekly_active" => return Ok(Measure::Active(WEEK)),
            "monthly_active" => return Ok(Measure::Active(MONTH)),
            "unique_session" => return unique(session_number()),
            "unique_group" => {
                return match node.math_group_type_index {
                    Some(_) => unique(actor),
                    None => Err(wrong("Choose the type of the groups to count.")),
                };
            }
            "first_time_for_user" | "first_time_for_group" => return Ok(Measure::First(false)),
            "first_matching_event_for_user" | "first_matching_event_for_group" => {
                return Ok(Measure::First(true));
            }
            "hogql" => {
                let text = node.math_hogql.as_deref().unwrap_or_default();
                let value = call("toFloat", [written(text)?]);
                return Ok(Measure::Events(call("ifNull", [value, 0i64.into()])));
            }
            _ => {}
        }
        if let Some(math) = math.strip_suffix("_count_per_actor")
            && let Some(result) = aggregate(math, field(["events"]))
        {
            return Ok(Measure::PerActor(result));
        }
        if node.math_property.is_none() {
            return match aggregate(math, null()) {
                Some(_) => Err(wrong("Choose the property to calculate with.")),
                None => Err(wrong(format!("Series cannot be measured as `{math}`."))),
            };
        }
        let unknown = || wrong(format!("Series cannot be measured as `{math}`."));
        match self.amount(node)? {
            Amount::Session(property) => {
                let result = aggregate(math, scaled(node, field(["number"])));
                Ok(Measure::Session(property, result.ok_or_else(unknown)?))
            }
            Amount::Event(value) => {
                Ok(Measure::Events(aggregate(math, value).ok_or_else(unknown)?))
            }
        }
    }

    /// Rows with `bucket`, `b` and `value`. `b` only with a breakdown, and `bucket`
    /// only without `total`.
    fn trends_events(
        &self,
        query: &TrendsQuery,
        job: &Job<'_>,
        breakdown: Option<&Breakdown>,
        total: bool,
    ) -> Result<Query, Error> {
        let range = &job.range;
        let time = || field(["timestamp"]);
        let values = breakdown.map(|breakdown| match job.cohort {
            Some(id) => array([id.to_string().into()]),
            None => breakdown.values(),
        });
        let bucket = |time: Expr| (!total).then(|| range.interval.start_of(time).named("bucket"));
        // The names of the columns that are there.
        let names = || {
            let bucket = (!total).then(|| field(["bucket"]));
            bucket
                .into_iter()
                .chain(values.is_some().then(|| field(["b"])))
        };
        let b = || values.clone().map(|values| values.named("b"));
        let copied = || {
            names().map(|name| {
                let label = name.to_string();
                name.named(label)
            })
        };
        let measure = self.measure(job.node)?;
        let mut all = self.trends_conditions(query, job)?;
        let actor = || self.trends_actor(job.node);
        let is_cumulative = query.display() == "ActionsLineGraphCumulative" && !total;
        let counts_once = is_cumulative && ["dau", "unique_group"].contains(&job.node.math());
        match measure {
            Measure::Events(_) if counts_once => {
                all.extend(range.conditions(&time()));
                let first = call("min", [range.interval.start_of(time())]);
                let inner = select([first.named("bucket")].into_iter().chain(b()))
                    .from("events")
                    .filter(and(all))
                    .group_by(
                        [actor()]
                            .into_iter()
                            .chain(values.is_some().then(|| field(["b"]))),
                    );
                Ok(select(copied().chain([call("count", []).named("value")]))
                    .from_query(inner.build(), "firsts")
                    .group_by(names())
                    .build())
            }
            Measure::Events(value) => {
                all.extend(range.conditions(&time()));
                Ok(select(
                    bucket(time())
                        .into_iter()
                        .chain(b())
                        .chain([value.named("value")]),
                )
                .from("events")
                .filter(and(all))
                .group_by(names())
                .build())
            }
            Measure::PerActor(value) => {
                all.extend(range.conditions(&time()));
                let count = call("count", []).named("events");
                let inner = select(bucket(time()).into_iter().chain(b()).chain([count]))
                    .from("events")
                    .filter(and(all))
                    .group_by([actor()].into_iter().chain(names()));
                Ok(select(copied().chain([value.named("value")]))
                    .from_query(inner.build(), "actors")
                    .group_by(names())
                    .build())
            }
            Measure::Session(property, value) => {
                all.extend(range.conditions(&time()));
                let session = call("any", [field(["session", &property])]).named("number");
                let inner = select(bucket(time()).into_iter().chain(b()).chain([session]))
                    .from("events")
                    .filter(and(all))
                    .group_by([session_number()].into_iter().chain(names()));
                Ok(select(copied().chain([value.named("value")]))
                    .from_query(inner.build(), "sessions_of_events")
                    .group_by(names())
                    .build())
            }
            Measure::First(is_matching) => {
                let inner = self.first_times(query, job, is_matching, b())?;
                let kept = values.is_some().then(|| field(["b"]).named("b"));
                let columns = bucket(field(["first"])).into_iter().chain(kept);
                Ok(select(columns.chain([call("count", []).named("value")]))
                    .from_query(inner, "firsts")
                    .group_by(names())
                    .build())
            }
            Measure::Active(days) if total => {
                // The people of the last week or month of the range.
                let mut last = range.clone();
                last.from = range.to.date().and_time(Default::default()) - Duration::days(days - 1);
                last.is_widened = false;
                all.extend(last.conditions(&time()));
                let value = call("uniqExact", [actor()]).named("value");
                Ok(select(b().into_iter().chain([value]))
                    .from("events")
                    .filter(and(all))
                    .group_by(names())
                    .build())
            }
            Measure::Active(days) => {
                let mut wide = range.clone();
                let origin = range.align(range.from);
                wide.from = origin - Duration::days(days);
                wide.is_widened = false;
                if range.interval < Interval::Day {
                    // The last hour counts as a whole.
                    let next = range.interval.shift(range.align(range.to), 1);
                    wide.to = next - Duration::microseconds(1);
                }
                all.extend(wide.conditions(&time()));
                let unit = range.interval.min(Interval::Day);
                let ticks = call(
                    "dateDiff",
                    [
                        unit.name().to_lowercase().into(),
                        range.moment(origin).into(),
                        unit.start_of(time()),
                    ],
                );
                let ticks = call("arraySort", [call("groupUniqArray", [ticks])]).named("ticks");
                let inner = select(b().into_iter().chain([ticks]))
                    .from("events")
                    .filter(and(all))
                    .group_by([actor()].into_iter().chain(names().skip(1)));
                // An actor counts from a tick on until the window after the last of them
                // ends: +1 where that begins and -1 where it stops.
                let changes = expr_template(
                    "arrayJoin(arrayConcat(
                        arrayMap(p -> (p.1, 1), arrayFilter(p -> p.1 - p.2 >= {window},
                            arrayZip(ticks, arrayPushFront(arrayPopBack(ticks), -1000000000)))),
                        arrayMap(p -> (p.1 + {window}, -1), arrayFilter(p -> p.2 - p.1 >= {window},
                            arrayZip(ticks, arrayPushBack(arrayPopFront(ticks), 1000000000))))))",
                    &[("window", window(days, unit).into())],
                )?;
                let kept = || values.is_some().then(|| field(["b"]));
                let changes = select(
                    kept()
                        .map(|b| b.named("b"))
                        .into_iter()
                        .chain([changes.named("change")]),
                )
                .from_query(inner.build(), "actors");
                let bucket = expr_template("change.1", &[])?.named("bucket");
                let value = expr_template("sum(change.2)", &[])?.named("value");
                let columns = [bucket].into_iter().chain(kept().map(|b| b.named("b")));
                Ok(select(columns.chain([value]))
                    .from_query(changes.build(), "changes")
                    .group_by(names())
                    .build())
            }
        }
    }

    /// Actors with the time of their `first` event, if that one meets the filters.
    pub(super) fn first_times(
        &self,
        query: &TrendsQuery,
        job: &Job<'_>,
        is_matching: bool,
        more: impl IntoIterator<Item = crate::hogql::ast::Column>,
    ) -> Result<Query, Error> {
        let mut narrow = self.narrowing(query, job)?;
        let mut which: Vec<Expr> = job.node.which(self.target)?.into_iter().collect();
        if is_matching {
            which.append(&mut narrow);
        }
        let actor = self.trends_actor(job.node);
        Ok(self.first_events(&job.range, which, narrow, actor, more))
    }

    /// One row for each actor whose first event of all time, of those that meet
    /// `which`, is in the range and meets `good`. `more` are columns of that event.
    pub(super) fn first_events(
        &self,
        range: &Range,
        which: Vec<Expr>,
        good: Vec<Expr>,
        actor: Expr,
        more: impl IntoIterator<Item = crate::hogql::ast::Column>,
    ) -> Query {
        let time = || field(["timestamp"]);
        let limits = range.conditions(&time());
        let (mut all, mut good) = (which, good);
        good.push(limits[0].clone());
        good.extend(range.gaps(&time()));
        all.push(limits[1].clone());
        let more = more.into_iter().map(|column| {
            let value = call("argMin", [column.expr, time()]);
            value.named(column.alias.unwrap_or_default())
        });
        let columns = [
            call("min", [time()]).named("first"),
            call("minIf", [time(), and(good)]).named("good"),
        ];
        select(columns.into_iter().chain(more))
            .from("events")
            .filter(and(all))
            .group_by([actor])
            .having(eq(field(["first"]), field(["good"])))
            .build()
    }

    async fn trends_lines(
        &self,
        query: &TrendsQuery,
        job: &Job<'_>,
        breakdown: Option<&Breakdown>,
        top: Option<&Top>,
        total: bool,
    ) -> Result<Lines, ApiError> {
        let range = &job.range;
        let age = self.age(range);
        let mut made = vec![];
        let mut own = breakdown.cloned();
        if let Some(Breakdown {
            kind: Kind::Properties(parts),
            ..
        }) = &mut own
            && parts.iter().any(|part| part.bins.is_some())
        {
            let limits = parts.iter().flat_map(|part| {
                let value = || part.number();
                [call("min", [value()]), call("max", [value()])]
            });
            let limits = limits
                .enumerate()
                .map(|(n, value)| value.named(format!("v{n}")));
            let mut all = self.trends_conditions(query, job).map_err(hogql)?;
            all.extend(range.conditions(&field(["timestamp"])));
            let limits = select(limits).from("events").filter(and(all));
            let answer = self.run(&limits.build(), age).await?;
            made.push(Made::of(&answer));
            let row = answer.rows.rows.first().cloned().unwrap_or_default();
            for (part, limits) in parts.iter_mut().zip(row.chunks(2)) {
                part.set_bins(limits[0].as_f64(), limits.get(1).and_then(Value::as_f64));
            }
        }
        let breakdown = own.as_ref();
        let math = job.node.math();
        let is_active = !total && ["weekly_active", "monthly_active"].contains(&math);
        let buckets = range.buckets().map_err(bad)?;
        let unit = range.interval.min(Interval::Day);
        let tick = |at: usize| match (unit, buckets.get(at), buckets.first()) {
            (Interval::Day, Some(at), Some(first)) => at.key - first.key,
            (unit, Some(at), Some(first)) => (at.key - first.key) / seconds(unit),
            _ => 0,
        };
        let smoothing = match query.display() {
            "SlopeGraph" => 1,
            _ => query.filter().smoothing_intervals.unwrap_or(1),
        };
        // The lines with the largest sum are shown, and smoothing changes the sums.
        let shares = shares(buckets.len(), smoothing);
        let plan = || -> Result<Query, Error> {
            let events = self.trends_events(query, job, breakdown, total)?;
            let Some(breakdown) = breakdown else {
                return Ok(events);
            };
            let weight = match is_active {
                true if smoothing > 1 => {
                    // It counts from its tick on until the end.
                    let mut rest = vec![0.0];
                    for share in shares.iter().rev() {
                        rest.push(rest[rest.len() - 1] + share);
                    }
                    rest.reverse();
                    expr_template(
                        "value * arrayElement({rest}, least(greatest(bucket, 0), {end}) + 1)",
                        &[
                            ("rest", array(rest.into_iter().map(Expr::from))),
                            ("end", (buckets.len() as i64).into()),
                        ],
                    )?
                }
                false if smoothing > 1 && !total => {
                    let others = buckets.iter().zip(&shares);
                    let others: Vec<_> = others.filter(|(_, share)| **share != 1.0).collect();
                    let days = others.iter().map(|(bucket, _)| {
                        let start = range.moment(bucket.start);
                        range.interval.start_of(start.into())
                    });
                    let own = others.iter().map(|(_, share)| (**share).into());
                    match others.is_empty() {
                        true => field(["value"]),
                        false => expr_template(
                            "value * if(has({days}, bucket), arrayElement({own}, indexOf({days}, bucket)), 1.0)",
                            &[("days", array(days)), ("own", array(own))],
                        )?,
                    }
                }
                // For how many ticks of the chart an actor counts.
                true => expr_template(
                    "value * ({end} - least(greatest(bucket, 0), {end}))",
                    &[("end", (tick(buckets.len().saturating_sub(1)) + 1).into())],
                )?,
                false => field(["value"]),
            };
            ranked(events, breakdown, top, total, math, weight)
        };
        let answer = self.run(&plan().map_err(hogql)?, age).await?;
        made.push(Made::of(&answer));

        let mut found: BTreeMap<Vec<String>, HashMap<i64, f64>> = BTreeMap::new();
        if breakdown.is_none() {
            found.insert(vec![], HashMap::new());
        }
        for row in &answer.rows.rows {
            let mut row = row.iter();
            let key = match if total { None } else { row.next() } {
                None => 0,
                Some(value) if is_active => value.as_i64().unwrap_or(0),
                Some(value) => match range.key(value.as_str().unwrap_or_default()) {
                    Some(key) => key,
                    None => return Err(ApiError::internal("a bucket is not a time")),
                },
            };
            let values = match breakdown {
                Some(_) => texts(row.next()),
                None => vec![],
            };
            *found.entry(values).or_default().entry(key).or_default() += number(row.next());
        }
        let is_cumulative = query.display() == "ActionsLineGraphCumulative";
        let lines = found.into_iter().map(|(values, points)| {
            if total {
                let value = points.get(&0).copied().unwrap_or(0.0);
                return (values, vec![value]);
            }
            let mut data: Vec<f64> = match is_active {
                true => {
                    let mut changes: Vec<(i64, f64)> = points.into_iter().collect();
                    changes.sort_unstable_by_key(|(tick, _)| *tick);
                    let mut changes = changes.into_iter().peekable();
                    let mut active = 0.0;
                    let each = (0..buckets.len()).map(|at| {
                        while let Some((_, change)) = changes.next_if(|(t, _)| *t <= tick(at)) {
                            active += change;
                        }
                        active
                    });
                    each.collect()
                }
                false => {
                    let points = buckets.iter().map(|bucket| points.get(&bucket.key));
                    points.map(|value| value.copied().unwrap_or(0.0)).collect()
                }
            };
            if is_cumulative {
                let mut sum = 0.0;
                for value in &mut data {
                    sum += *value;
                    *value = sum;
                }
            }
            if smoothing > 1 {
                let average = |end: usize| {
                    let part = &data[(end + 1).saturating_sub(smoothing)..=end];
                    (part.iter().sum::<f64>() / part.len() as f64).floor()
                };
                data = (0..data.len()).map(average).collect();
            }
            (values, data)
        });
        let mut lines: Vec<_> = lines.collect();
        let class = |values: &[String]| {
            let has = |label: &str| values.iter().any(|value| value == label);
            match (has(OTHER), has(NONE)) {
                (true, _) => 2,
                (_, true) => 1,
                _ => 0,
            }
        };
        let size = |data: &[f64]| data.iter().sum::<f64>();
        lines.sort_by(|(a, x), (b, y)| {
            let by_class = class(a).cmp(&class(b));
            by_class.then(size(y).total_cmp(&size(x))).then(a.cmp(b))
        });
        let made = Made::all(made);
        Ok(Lines { made, lines })
    }
}

/// How much the number of each interval adds to the sum of a smoothed line: it is a
/// part of the average of its own interval and of the next ones. Rounding is left out.
fn shares(count: usize, smoothing: usize) -> Vec<f64> {
    let share = |at: usize| {
        let ends = at..count.min(at.saturating_add(smoothing.max(1)));
        let parts: f64 = ends
            .map(|end| 1.0 / (end + 1).min(smoothing.max(1)) as f64)
            .sum();
        // Without the errors of adding thirds.
        (parts * 1e9).round() / 1e9
    };
    (0..count).map(share).collect()
}

/// Seconds of an interval that is at most an hour.
fn seconds(unit: Interval) -> i64 {
    match unit {
        Interval::Second => 1,
        Interval::Minute => 60,
        _ => 3600,
    }
}

/// So many days, in the unit.
fn window(days: i64, unit: Interval) -> i64 {
    match unit {
        Interval::Day => days,
        unit => days * 86_400 / seconds(unit),
    }
}

fn texts(value: Option<&Value>) -> Vec<String> {
    let list = value.and_then(Value::as_array).into_iter().flatten();
    list.map(|value| value.as_str().unwrap_or_default().to_owned())
        .collect()
}

/// Puts the smaller values of the breakdown together.
fn ranked(
    events: Query,
    breakdown: &Breakdown,
    top: Option<&Top>,
    total: bool,
    math: &str,
    weight: Expr,
) -> Result<Query, Error> {
    let bucket = || (!total).then(|| field(["bucket"]).named("bucket"));
    let columns = || {
        let own = ["b", "value"].map(|name| field([name]).named(name));
        bucket().into_iter().chain(own)
    };
    let limit = i64::try_from(breakdown.limit).unwrap_or(i64::MAX);
    let is_other = match top {
        Some(top) => {
            let shown = array(
                top.values
                    .iter()
                    .map(|values| values.join(SEPARATOR).into()),
            );
            let own = call("arrayStringConcat", [field(["b"]), SEPARATOR.into()]);
            not(call("has", [shown, own]))
        }
        None => compare(CompareOp::Gt, field(["place"]), limit),
    };
    // No values were found. Lists need a type.
    let is_other = match top.is_some_and(|top| top.values.is_empty()) {
        true => true.into(),
        false => is_other,
    };
    let ordered = match (top.is_some(), total) {
        (true, _) => events,
        (_, true) => {
            let place = expr_template("row_number() OVER (ORDER BY value DESC, b ASC)", &[])?;
            select(columns().chain([place.named("place")]))
                .from_query(events, "sums")
                .build()
        }
        _ => {
            let all = expr_template("sum({w}) OVER (PARTITION BY b)", &[("w", weight)])?;
            let weighed = select(columns().chain([all.named("weight")]))
                .from_query(events, "sums")
                .build();
            let place = expr_template(
                "dense_rank() OVER (ORDER BY has(b, {none}) ASC, weight DESC, b ASC)",
                &[("none", NONE.into())],
            )?;
            select(columns().chain([place.named("place")]))
                .from_query(weighed, "weighed")
                .build()
        }
    };
    let others = array(breakdown.parts().iter().map(|_| OTHER.into()));
    let own = match breakdown.parts().is_empty() {
        true => field(["b"]),
        false => call("if", [is_other, others, field(["b"])]),
    };
    let merge = match (math, total) {
        ("max", _) => "max",
        ("min", _) => "min",
        ("avg", true) => "avg",
        _ => "sum",
    };
    let value = call(merge, [field(["value"])]).named("total");
    let by = (!total).then(|| field(["bucket"]));
    Ok(
        select(bucket().into_iter().chain([own.named("shown"), value]))
            .from_query(ordered, "ranked")
            .group_by(by.into_iter().chain([field(["shown"])]))
            .build(),
    )
}

impl Item {
    /// What it is sorted by.
    fn size(&self) -> f64 {
        self.total.unwrap_or_else(|| self.data.iter().sum())
    }

    fn json(self) -> Value {
        let mut value = json!({
            "label": self.label,
            "order": self.order,
            "custom_name": self.custom_name,
            "count": json_number(self.count),
        });
        let numbers = self.data.into_iter().map(json_number);
        match self.total {
            Some(total) => {
                value["aggregated_value"] = json_number(total);
                value["data"] = match self.formula {
                    Some(_) => Value::Null,
                    None => json!([]),
                };
                value["days"] = json!([]);
            }
            None => {
                value["data"] = numbers.collect();
                value["days"] = json!(self.axis.days);
                value["labels"] = json!(self.axis.labels);
                if self.formula == Some(true) {
                    value["aggregated_value"] = 0.into();
                }
            }
        }
        if let Some(breakdown) = self.breakdown {
            value["breakdown_value"] = breakdown;
        }
        if let Some(label) = self.compare {
            value["compare"] = true.into();
            value["compare_label"] = label.into();
        }
        if let Some((events, others)) = self.events {
            value["breakdown_event_count"] = json_number(events);
            if let Some(others) = others {
                value["breakdown_other_values_count"] = json_number(others);
            }
        }
        value
    }
}

/// Replaces the series by the results of the formulas.
fn calculate(
    formulas: &[FormulaNode],
    series: Vec<Vec<Item>>,
    query: &TrendsQuery,
    ranges: usize,
    sorts_cohorts: bool,
) -> Result<Vec<Item>, ApiError> {
    let count = query.series.len();
    let is_cohort = query.breakdown_filter.is_some() && series.len() > count * ranges;
    let mut results = vec![];
    for (order, node) in formulas.iter().enumerate() {
        let formula = Formula::read(&node.formula, count).map_err(bad)?;
        for part in series.chunks(series.len() / ranges.max(1)) {
            // Each value of the breakdown, sorted as people do.
            let mut keys: Vec<Option<&Value>> = vec![];
            for item in part.iter().flatten() {
                if !keys.contains(&item.breakdown.as_ref()) {
                    keys.push(item.breakdown.as_ref());
                }
            }
            if !is_cohort || sorts_cohorts {
                keys.sort_by_cached_key(|key| key.map(natural));
            }
            let mut own: Vec<Item> = vec![];
            for key in keys {
                let mut rows: Vec<Option<&Item>> = vec![None; count];
                for item in part.iter().flatten() {
                    if item.breakdown.as_ref() == key {
                        rows[item.order] = Some(item);
                    }
                }
                let Some(first) = rows.iter().flatten().next() else {
                    continue;
                };
                let row = |get: &dyn Fn(&Item) -> f64| {
                    let values = rows.iter().map(|item| item.map_or(0.0, get));
                    formula.value(&values.collect::<Vec<_>>())
                };
                let mut item = Item::clone(first);
                item.data = (0..first.data.len())
                    .map(|at| row(&|item| item.data.get(at).copied().unwrap_or(0.0)))
                    .collect();
                match first.total {
                    Some(_) => item.total = Some(row(&|item| item.total.unwrap_or(0.0))),
                    // Of a quotient: that of the sums, not the sum of the quotients.
                    None => item.count = row(&|item| item.data.iter().sum()),
                }
                let name = node.custom_name.clone().filter(|name| !name.is_empty());
                item.label = name
                    .clone()
                    .unwrap_or_else(|| format!("Formula ({})", node.formula));
                item.custom_name = name;
                item.order = order;
                item.formula = Some(rows.first().is_some_and(Option::is_none));
                own.push(item);
            }
            if ranges > 1 {
                own.sort_by(|a, b| b.count.total_cmp(&a.count));
            } else if !is_cohort || sorts_cohorts {
                // Lists have no place of their own for "Other" and for no value.
                let class = |item: &Item| match item.breakdown.as_ref().and_then(Value::as_str) {
                    Some(OTHER) => 2,
                    Some(NONE) => 1,
                    _ => 0,
                };
                let size = |item: &Item| match (item.total, item.formula) {
                    (None, Some(true)) => 0.0,
                    _ => item.size(),
                };
                let name = |item: &Item| item.breakdown.as_ref().map(quoted);
                own.sort_by(|a, b| {
                    let pairs = b.data.iter().zip(&a.data);
                    let by_data = pairs.map(|(b, a)| b.total_cmp(a));
                    class(a)
                        .cmp(&class(b))
                        .then(size(b).total_cmp(&size(a)))
                        .then(b.count.total_cmp(&a.count))
                        .then(by_data.fold(Ordering::Equal, Ordering::then))
                        .then_with(|| name(b).cmp(&name(a)))
                });
            }
            results.extend(own);
        }
    }
    Ok(results)
}

/// A key that sorts "item 9" before "Item 10".
fn natural(value: &Value) -> Vec<Vec<(String, Option<u128>)>> {
    let parts = |text: &str| {
        let mut parts = vec![];
        let mut rest = text;
        while !rest.is_empty() {
            let digits = rest.find(|c: char| c.is_ascii_digit());
            let (word, more) = rest.split_at(digits.unwrap_or(rest.len()));
            let end = more.find(|c: char| !c.is_ascii_digit());
            let (number, more) = more.split_at(end.unwrap_or(more.len()));
            let number = (!number.is_empty()).then(|| number.parse().unwrap_or(u128::MAX));
            parts.push((word.to_lowercase(), number));
            rest = more;
        }
        parts
    };
    let one = |value: &Value| match value.as_str() {
        Some(text) => parts(text),
        None => parts(&value.to_string()),
    };
    match value {
        Value::Array(list) => list.iter().map(one).collect(),
        value => vec![one(value)],
    }
}

/// The value as Python writes it.
fn quoted(value: &Value) -> String {
    match value {
        Value::String(text) => format!("'{text}'"),
        Value::Array(list) => {
            let list: Vec<_> = list.iter().map(quoted).collect();
            format!("[{}]", list.join(", "))
        }
        value => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_of_a_smoothed_line() {
        assert_eq!(shares(3, 1), [1.0, 1.0, 1.0]);
        assert_eq!(shares(2, 2), [1.5, 0.5]);
        assert_eq!(shares(5, 2), [1.5, 1.0, 1.0, 1.0, 0.5]);
        assert_eq!(shares(1, 7), [1.0]);
        // The sum of the averages of 6, 0, 0 is 6 + 3 + 2.
        assert!((shares(3, 3)[0] * 6.0 - 11.0).abs() < 1e-6);
    }

    #[test]
    fn natural_order() {
        let mut values = [
            json!("item 10"),
            json!("Item 9"),
            json!("item 9b"),
            json!("$none"),
            json!(["a", "2"]),
            json!(["a", "11"]),
            json!(12),
            json!(7),
            json!("item 99999999999999999999999999999999999999999999"),
        ];
        values.sort_by_cached_key(natural);
        let found: Vec<_> = values.iter().map(quoted).collect();
        let expected = "7 12 '$none' ['a', '2'] ['a', '11'] 'Item 9' 'item 9b' 'item 10' \
            'item 99999999999999999999999999999999999999999999'";
        assert_eq!(found.join(" "), expected);
    }
}
