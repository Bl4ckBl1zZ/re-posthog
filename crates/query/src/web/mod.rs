//! The queries of web analytics, in PostHog's formats.
//!
//! As there, sessions count for the period in which they started, and events only if they
//! are in one of the periods themselves.

mod goals;
mod overview;
mod sessions;
mod stats;
mod tables;

use std::sync::Arc;

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::engine::{Answer, QueryError, Target, read};
use crate::filters::{Scope, cleaned, is_empty, wrong};
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;
use crate::insights::{CompareInput, DateInput, Insight, Interval, Node as Series, Range};
use crate::insights::{id, resolved};
use crate::work::aside;

pub(crate) const KINDS: [&str; 6] = [
    "WebOverviewQuery",
    "WebStatsTableQuery",
    "WebGoalsQuery",
    "WebExternalClicksTableQuery",
    "WebVitalsPathBreakdownQuery",
    "SessionAttributionExplorerQuery",
];

/// All of these queries. Each uses a part of the fields.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Node {
    kind: String,
    date_range: Option<DateInput>,
    properties: Value,
    filter_test_accounts: Option<bool>,
    do_path_cleaning: Option<bool>,
    compare_filter: Option<CompareInput>,
    conversion_goal: Option<Goal>,
    /// A name and `ASC` or `DESC`.
    order_by: Option<Vec<String>>,
    limit: Option<u32>,
    offset: Option<u32>,

    breakdown_by: Option<String>,
    include_bounce_rate: Option<bool>,
    include_avg_time_on_page: Option<bool>,
    include_host: Option<bool>,

    strip_query_params: Option<bool>,

    percentile: Option<String>,
    metric: Option<String>,
    thresholds: Option<(f64, f64)>,
    min_samples: Option<u32>,

    group_by: Option<Vec<String>>,
    filters: Option<SessionFilters>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Goal {
    /// Some clients send it as text.
    action_id: Value,
    custom_event_name: Option<String>,
    properties: Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SessionFilters {
    date_range: Option<DateInput>,
    properties: Value,
}

/// What cannot be built says why.
type Built<T> = Result<T, crate::hogql::Error>;

/// A query and everything that it depends on.
struct Web {
    node: Node,
    target: Target,
    current: Range,
    previous: Option<Range>,
}

/// Which filters a part of the query uses.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    All,
    /// For the page where a session began, whichever page the filter names.
    NoPath,
    /// For events that tell about the page before.
    PreviousPath,
}

fn is_path(filter: &Value) -> bool {
    let kind = filter.get("type").and_then(Value::as_str);
    filter.get("key").and_then(Value::as_str) == Some("$pathname")
        && kind.is_none_or(|kind| kind == "event")
}

/// The filters for this part, also inside of groups.
fn picked(filter: &Value, pick: Pick) -> Value {
    match filter {
        Value::Array(list) => {
            let list = list
                .iter()
                .filter(|one| pick != Pick::NoPath || !is_path(one));
            list.map(|one| picked(one, pick)).collect()
        }
        Value::Object(group) if group.contains_key("values") => {
            let mut group = group.clone();
            let values = picked(&filter["values"], pick);
            group.insert("values".into(), values);
            Value::Object(group)
        }
        one if pick == Pick::PreviousPath && is_path(one) => {
            let mut one = one.clone();
            one["key"] = "$prev_pageview_pathname".into();
            one
        }
        one => one.clone(),
    }
}

impl Web {
    /// Reads the periods. "All time" begins with the first page.
    async fn new(insight: &Insight<'_>, node: Node) -> Result<Self, ApiError> {
        let input = node.date_range.clone().unwrap_or_default();
        let pages = ["$pageview", "$screen"].map(|event| Series {
            kind: "EventsNode".into(),
            event: Some(event.into()),
            ..Series::default()
        });
        let current = insight.range(&input, Interval::Day, &pages).await?;
        let compare = node.compare_filter.as_ref();
        let to = compare.and_then(|filter| filter.compare_to.as_deref());
        let is_compared = to.is_some() || compare.is_some_and(|c| c.compare == Some(true));
        let friendly = insight.setting("human_friendly_comparison_periods") == &Value::Bool(true);
        let previous = is_compared.then(|| current.compared(&input, to, friendly, false));
        let previous = previous.transpose();
        let previous = previous.map_err(|text| ApiError::invalid("query", text))?;
        Ok(Self {
            node,
            target: insight.target.clone(),
            current,
            previous,
        })
    }

    /// `time` is in the current period.
    fn now(&self, time: &Expr) -> Expr {
        and(self.current.conditions(time))
    }

    /// `time` is in the period before. False without a comparison.
    fn before(&self, time: &Expr) -> Expr {
        match &self.previous {
            Some(range) => and(range.conditions(time)),
            None => false.into(),
        }
    }

    /// When the session of an event began. Only for asking whether that is in one of the
    /// periods: it can be another time of the same ones.
    fn session_start(&self) -> Expr {
        let ranges = [Some(&self.current), self.previous.as_ref()];
        let ranges = || ranges.into_iter().flatten();
        if ranges().any(|range| range.days_of_week.is_some() || range.only_ends) {
            return field(["session", "$start_timestamp"]);
        }
        let limits = ranges().flat_map(|range| [range.moment(range.first()), range.end()]);
        call(
            "sessionStartOfPeriods",
            limits.map(Expr::from).collect::<Vec<_>>(),
        )
    }

    /// `time` is in one of the periods.
    fn during(&self, time: &Expr) -> Expr {
        if self.previous.is_none() {
            return self.now(time);
        }
        // The outer limits first, since only these limit what is read.
        let (from, to) = self.limits_of_periods();
        and([
            compare(CompareOp::GtEq, time.clone(), from),
            compare(CompareOp::LtEq, time.clone(), to),
            or([self.now(time), self.before(time)]),
        ])
    }

    /// The first and the last moment of both periods.
    fn limits_of_periods(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        let limits = |range: &Range| (range.moment(range.first()), range.end());
        let (from, to) = limits(&self.current);
        let before = self.previous.as_ref().map(limits);
        before.map_or((from, to), |(first, last)| (from.min(first), to.max(last)))
    }

    fn event_filters(&self, pick: Pick) -> Built<Expr> {
        self.filters_on_events(&picked(&self.node.properties, pick))
    }

    fn filters_on_events(&self, filters: &Value) -> Built<Expr> {
        let mut all = vec![];
        if !is_empty(filters) {
            all.push(self.target.filter("events", Scope::Event, filters)?);
        }
        if self.node.filter_test_accounts == Some(true) {
            all.push(self.target.without_test_accounts("events", Scope::Event)?);
        }
        Ok(and(all))
    }

    /// The event reaches the conversion goal.
    fn goal(&self) -> Built<Option<Expr>> {
        let Some(goal) = &self.node.conversion_goal else {
            return Ok(None);
        };
        let is_met = match (&goal.action_id, &goal.custom_event_name) {
            (Value::Null, Some(name)) => eq(field(["event"]), name.as_str()),
            (Value::Null, None) => {
                return Err(wrong("The conversion goal has no action and no event."));
            }
            (wanted, _) => {
                let mut actions = self.target.environment.actions.iter();
                let action = actions.find(|action| Some(action.id) == id(wanted));
                let action = action.ok_or_else(|| wrong("There is no such action."))?;
                self.target.action("events", &action.steps)?
            }
        };
        let mut all = vec![is_met];
        if !is_empty(&goal.properties) {
            all.push(
                self.target
                    .filter("events", Scope::Event, &goal.properties)?,
            );
        }
        Ok(Some(and(all)))
    }

    fn clean(&self, path: Expr) -> Expr {
        match self.node.do_path_cleaning {
            Some(true) => cleaned(path, &self.target.rules()),
            _ => path,
        }
    }

    /// The first part of `orderBy`, and whether the largest come first.
    fn order(&self) -> (Option<&str>, bool) {
        let order = self.node.order_by.as_deref().unwrap_or_default();
        let descending = order.get(1).is_none_or(|way| way != "ASC");
        (order.first().map(String::as_str), descending)
    }

    fn limits(&self) -> (u32, u32) {
        let limit = self.node.limit.filter(|limit| *limit > 0).unwrap_or(100);
        (limit.min(10_000), self.node.offset.unwrap_or(0))
    }
}

fn is_page() -> Expr {
    is_in(field(["event"]), ["$pageview".into(), "$screen".into()])
}

fn in_session() -> Expr {
    compare(CompareOp::NotEq, field(["$session_id"]), "")
}

fn timestamp() -> Expr {
    field(["timestamp"])
}

fn columns<const N: usize>(names: [&str; N]) -> Vec<String> {
    names.map(|name| format!("context.columns.{name}")).into()
}

/// The answer before the engine adds when it was calculated.
struct Results {
    columns: Option<Vec<String>>,
    results: Value,
    has_more: bool,
}

/// Runs what `make` builds. `T` is what the result needs besides the rows.
async fn ask<T: Send + 'static>(
    insight: &Insight<'_>,
    web: &Arc<Web>,
    make: impl FnOnce(&Web) -> Built<(Query, T)> + Send + 'static,
) -> Result<(Answer, T), ApiError> {
    let own = web.clone();
    let made = aside(move || Ok::<_, QueryError>(make(&own)?)).await;
    let (query, rest) = made.map_err(QueryError::for_reader)?;
    let answer = insight.run(&query, insight.age(&web.current)).await?;
    Ok((answer, rest))
}

pub(crate) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let mut node: Node = read("query", node)?;
    if let Some(filters) = &node.filters {
        node.date_range = filters.date_range.clone();
    }
    let web = Arc::new(Web::new(insight, node).await?);
    let (answer, results) = match web.node.kind.as_str() {
        "WebOverviewQuery" => overview::run(insight, &web).await,
        "WebStatsTableQuery" => stats::run(insight, &web).await,
        "WebGoalsQuery" => goals::run(insight, &web).await,
        "WebExternalClicksTableQuery" => tables::clicks(insight, &web).await,
        "WebVitalsPathBreakdownQuery" => tables::vitals(insight, &web).await,
        _ => tables::attribution(insight, &web).await,
    }?;
    let mut more = Map::new();
    more.insert("resolved_date_range".into(), resolved(&web.current));
    if let Some(previous) = &web.previous {
        more.insert("resolved_compare_date_range".into(), resolved(previous));
    }
    Ok(QueryResponse {
        results: results.results,
        columns: results.columns,
        types: None,
        has_more: results.has_more,
        is_cached: answer.is_cached,
        calculated_at: answer.calculated_at,
        more,
    })
}

type Found = Result<(Answer, Results), ApiError>;
