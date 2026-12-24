//! Insights: trends, funnels and so on, in PostHog's formats of queries and results.
//!
//! The database counts, and this code fills in the days without events, names the
//! series and calculates with them.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use app_core::error::ApiError;
use app_core::query::{QueryRequest, QueryResponse};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::engine::{Answer, Engine, QueryError, Run, Target};
use crate::execute::{Limits, RunError};
use crate::filters::Scope;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;
use crate::hogql::{Error, Options};

mod actors;
mod breakdown;
mod correlation;
mod displays;
mod formula;
mod funnels;
mod lifecycle;
mod nodes;
mod paths;
mod places;
mod range;
mod retention;
mod steps;
mod stickiness;
mod trends;
mod walks;

pub(crate) use nodes::{Node, id};
pub(crate) use range::{DateInput, Interval, Range};
pub(crate) use trends::CompareInput;

/// More rows are an error, since a chart without some of its data is wrong.
const MAX_ROWS: u64 = 200_000;
/// Longer than for SQL that people write. Over 90 million events with 2 CPUs, a tile that takes
/// 10 s alone needed more than 120 s when five people opened their dashboards and the server had
/// little CPU left. Not more than `deploy/compose.yml` allows, or ClickHouse refuses all of them.
const TIMEOUT: Duration = Duration::from_secs(300);

/// Runs the queries of one insight.
pub(crate) struct Insight<'a> {
    pub engine: &'a Engine,
    pub target: &'a Target,
    /// How old a result may be, if it does not follow from the range.
    max_age: Option<Duration>,
    /// The HogQL of what was asked, if somebody wants to read it.
    written: Option<Mutex<Vec<String>>>,
}

fn bad(message: impl Into<String>) -> ApiError {
    ApiError::invalid("query", message.into())
}

fn hogql(error: Error) -> ApiError {
    QueryError::HogQl(error).for_reader()
}

fn read<T: for<'de> Deserialize<'de>>(node: &Value) -> Result<T, ApiError> {
    crate::engine::read("query", node)
}

/// What several queries were made from.
#[derive(Debug, Clone, Copy)]
struct Made {
    is_cached: bool,
    at: DateTime<Utc>,
}

impl Made {
    fn of(answer: &Answer) -> Self {
        Self {
            is_cached: answer.is_cached,
            at: answer.calculated_at,
        }
    }

    fn all(list: impl IntoIterator<Item = Self>) -> Self {
        let mut list = list.into_iter();
        let now = Self {
            is_cached: false,
            at: Utc::now(),
        };
        let first = list.next().unwrap_or(now);
        list.fold(first, |all, one| Self {
            is_cached: all.is_cached && one.is_cached,
            at: all.at.min(one.at),
        })
    }

    fn response(self, results: Value) -> QueryResponse {
        QueryResponse {
            results,
            columns: None,
            types: None,
            has_more: false,
            is_cached: self.is_cached,
            calculated_at: self.at,
            more: Map::new(),
        }
    }
}

pub(crate) fn resolved(range: &Range) -> Value {
    let zone = range.clock.timezone;
    let text = |time| crate::execute::write_time(time, zone);
    json!({"date_from": text(range.start()), "date_to": text(range.end())})
}

impl Insight<'_> {
    pub async fn retention(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        retention::run(self, node).await
    }

    pub async fn paths(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        paths::run(self, node).await
    }

    pub async fn lifecycle(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        lifecycle::run(self, node).await
    }

    pub async fn stickiness(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        stickiness::run(self, node).await
    }
}

impl<'a> Insight<'a> {
    pub fn new(engine: &'a Engine, target: &'a Target, max_age: Option<Duration>) -> Self {
        Self {
            engine,
            target,
            max_age,
            written: None,
        }
    }

    /// The HogQL that an insight asks for: one text for each query, and `results` has them. The
    /// queries run as well, since the later ones can depend on what the first ones have found.
    pub async fn as_sql(
        engine: &'a Engine,
        target: &'a Target,
        node: &Value,
    ) -> Result<QueryResponse, ApiError> {
        let mut insight = Self::new(engine, target, None);
        insight.written = Some(Mutex::default());
        let mut answer = match node["kind"].as_str().unwrap_or_default() {
            "TrendsQuery" => insight.trends(node).await,
            "FunnelsQuery" => insight.funnels(node).await,
            "RetentionQuery" => insight.retention(node).await,
            "PathsQuery" => insight.paths(node).await,
            "LifecycleQuery" => insight.lifecycle(node).await,
            "StickinessQuery" => insight.stickiness(node).await,
            kind => Err(bad(format!("Queries of kind `{kind}` have no SQL."))),
        }?;
        let written = insight.written.take().unwrap_or_default();
        let written = written.into_inner().unwrap_or_else(PoisonError::into_inner);
        answer.results = written.into();
        answer.has_more = false;
        answer.columns = None;
        answer.types = None;
        answer.more = Map::new();
        Ok(answer)
    }

    fn write(&self, query: &Query) {
        if let Some(written) = &self.written {
            let text = query.to_string();
            let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
            // Both periods of a comparison can ask for the same values of a breakdown.
            if !written.contains(&text) {
                written.push(text);
            }
        }
    }

    /// Recent days change, so results of short ranges are newer.
    pub fn age(&self, range: &Range) -> Duration {
        let minutes = match range.interval {
            Interval::Second | Interval::Minute => 1,
            Interval::Hour => 3,
            _ if (range.to - range.from).num_days() <= 7 => 3,
            _ => 15,
        };
        self.max_age.unwrap_or(Duration::from_secs(minutes * 60))
    }

    pub async fn run(&self, query: &Query, age: Duration) -> Result<Answer, ApiError> {
        self.write(query);
        self.ask(query, age).await
    }

    async fn ask(&self, query: &Query, age: Duration) -> Result<Answer, ApiError> {
        let run = Run {
            options: Options {
                default_limit: MAX_ROWS,
                max_limit: MAX_ROWS,
                now: self.target.clock.now,
                ..Options::default()
            },
            limits: Limits {
                timeout: TIMEOUT,
                ..Limits::default()
            },
            max_age: age,
        };
        let answer = self.engine.query(self.target, query, &run).await;
        let answer = answer.map_err(QueryError::for_reader)?;
        if answer.rows.has_more {
            return Err(bad(
                "The result is too large. Use a shorter range, longer intervals or fewer values.",
            ));
        }
        Ok(answer)
    }

    /// Folds the rows of a query into one value: see [`Engine::fold`].
    async fn fold<S>(
        &self,
        query: &Query,
        age: Duration,
        rules: String,
        each: impl FnMut(&mut S, &[u8]) -> Result<(), RunError> + Send,
    ) -> Result<(S, Made), ApiError>
    where
        S: Default + Serialize + DeserializeOwned + Send,
    {
        self.write(query);
        let rows = u32::MAX.into();
        let run = Run {
            options: Options {
                default_limit: rows,
                max_limit: rows,
                now: self.target.clock.now,
                ..Options::default()
            },
            limits: Limits {
                // The rows are not kept.
                result_bytes: 8_000_000_000,
                timeout: TIMEOUT,
                ..Limits::default()
            },
            max_age: age,
        };
        let done = self.engine.fold(self.target, query, &run, rules, each);
        let (all, at, is_cached) = done.await.map_err(QueryError::for_reader)?;
        Ok((all, Made { is_cached, at }))
    }

    /// The conditions of the whole insight.
    fn shared_filters(
        &self,
        properties: &Value,
        no_tests: Option<bool>,
    ) -> Result<Vec<Expr>, Error> {
        let mut all = vec![];
        if no_tests == Some(true) {
            all.push(self.target.without_test_accounts("events", Scope::Event)?);
        }
        if !crate::filters::is_empty(properties) {
            all.push(self.target.filter("events", Scope::Event, properties)?);
        }
        Ok(all)
    }

    /// The range, for which "all time" needs the first event.
    pub async fn range(
        &self,
        input: &DateInput,
        interval: Interval,
        series: &[Node],
    ) -> Result<Range, ApiError> {
        let mut earliest = None;
        if input.is_all() {
            let mut which = vec![];
            for node in series {
                which.push(node.condition(self.target).map_err(hogql)?);
            }
            // Earlier ones have a wrong clock.
            let start = DateTime::from_timestamp(1_420_070_400, 0).unwrap_or_default();
            let mut query = select([call("min", [field(["timestamp"])]).named("t")])
                .from("events")
                .filter(compare(CompareOp::GtEq, field(["timestamp"]), start));
            if !which.is_empty() {
                query = query.filter(or(which));
            }
            // Only finds the first day, so nobody wants to read it.
            let answer = self.ask(&query.build(), Duration::from_secs(3600)).await?;
            let time = answer
                .rows
                .rows
                .first()
                .and_then(|row| row.first()?.as_str());
            let time = time.and_then(|time| DateTime::parse_from_rfc3339(time).ok());
            // Without events, ClickHouse gives 1970.
            earliest = time.map(|time| time.to_utc()).filter(|time| *time >= start);
        }
        Range::new(self.target.clock, input, interval, earliest).map_err(bad)
    }

    /// A setting of the team in PostHog's name.
    pub fn setting(&self, name: &str) -> &Value {
        &self.target.team.settings[name]
    }

    /// Who did it: the person, or the group of this type.
    fn actor(&self, group: Option<u8>) -> Expr {
        match group {
            Some(index) => field([format!("$group_{index}")]),
            None if self.setting("aggregate_users_by_distinct_id") == &Value::Bool(true) => {
                field(["distinct_id"])
            }
            None => field(["person_id"]),
        }
    }
}

/// Lays the filters of a dashboard over an insight.
pub(crate) fn laid_over(node: &Value, request: &QueryRequest) -> Result<Value, ApiError> {
    let mut node = node.clone();
    let over = match &request.filters_override {
        None | Some(Value::Null) => return Ok(node),
        Some(Value::Object(over)) => over,
        Some(_) => {
            return Err(ApiError::invalid(
                "filters_override",
                "This is not an object.",
            ));
        }
    };
    let kind = node["kind"].as_str().unwrap_or_default().to_owned();
    let Some(query) = node.as_object_mut() else {
        return Ok(node);
    };
    let given = |name: &str| {
        over.get(name)
            .filter(|value| !crate::filters::is_empty(value))
    };
    if given("date_from").is_some() || given("date_to").is_some() {
        let range = query.entry("dateRange").or_insert(Value::Null);
        if !range.is_object() {
            *range = json!({});
        }
        range["date_from"] = given("date_from").cloned().unwrap_or_default();
        range["date_to"] = given("date_to").cloned().unwrap_or_default();
        if let Some(explicit) = given("explicitDate") {
            range["explicitDate"] = explicit.clone();
        }
    }
    if let Some(properties) = given("properties") {
        let own = query.remove("properties").unwrap_or_default();
        let both = json!({"type": "AND", "values": [own, properties]});
        query.insert("properties".into(), both);
    }
    let has_interval = [
        "TrendsQuery",
        "FunnelsQuery",
        "LifecycleQuery",
        "StickinessQuery",
    ];
    let has_compare = ["TrendsQuery", "FunnelsQuery", "StickinessQuery"];
    let has_breakdown = ["TrendsQuery", "FunnelsQuery", "RetentionQuery"];
    for (from, to, kinds) in [
        ("breakdown_filter", "breakdownFilter", &has_breakdown[..]),
        ("interval", "interval", &has_interval[..]),
        ("compareFilter", "compareFilter", &has_compare[..]),
        ("filterTestAccounts", "filterTestAccounts", &[][..]),
    ] {
        if let Some(value) = given(from)
            && (kinds.is_empty() || kinds.contains(&kind.as_str()))
        {
            query.insert(to.into(), value.clone());
        }
    }
    Ok(node)
}

/// A number of the database, or 0.
fn number(value: Option<&Value>) -> f64 {
    value.and_then(Value::as_f64).unwrap_or(0.0)
}

/// Whole numbers without `.0`.
fn json_number(number: f64) -> Value {
    match number.fract() == 0.0 && number.abs() < 9e15 {
        true => (number as i64).into(),
        false => number.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clickhouse_allows_the_time_of_insights() {
        let compose = include_str!("../../../../deploy/compose.yml");
        let start = "<max_execution_time><min>1</min><max>";
        let (_, rest) = compose.split_once(start).unwrap();
        let (most, _) = rest.split_once('<').unwrap();
        assert!(TIMEOUT.as_secs() <= most.parse::<u64>().unwrap());
    }
}
