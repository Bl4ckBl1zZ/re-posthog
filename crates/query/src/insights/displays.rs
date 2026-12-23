//! Charts of trends that are not numbers over time: box plots, and the hours of the week.

use std::collections::{BTreeMap, HashMap};

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use chrono::Duration;
use serde::Deserialize;
use serde_json::{Value, json};

use super::nodes::Node;
use super::range::{Interval, Range};
use super::trends::{Amount, Job, TrendsQuery};
use super::{Insight, Made, bad, hogql, json_number, number, read, resolved};
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

/// The part of the query that only the heat map has.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct HeatmapQuery {
    calendar_heatmap_filter: Option<HeatmapFilter>,
    conversion_goal: Option<Goal>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct HeatmapFilter {
    /// People count only when their sessions began.
    bucket_by_session_start: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Goal {
    action_id: Value,
    custom_event_name: Option<String>,
}

/// No session is longer than this.
const LONGEST_SESSION: i64 = 24;

const BOX: [&str; 7] = ["min", "p25", "median", "p75", "max", "mean", "count"];

impl Insight<'_> {
    /// The spread of a number, for each series and each day.
    pub(super) async fn box_plot(&self, query: &TrendsQuery) -> Result<QueryResponse, ApiError> {
        let (range, _) = self.trends_ranges(query).await?;
        let has_property = |node: &Node| node.math_property.as_ref().is_some_and(|p| !p.is_empty());
        if !query.series.iter().all(has_property) {
            return Err(bad("A numeric property must be selected for box plot."));
        }
        let buckets = range.buckets().map_err(bad)?;
        let mut results = vec![];
        let mut made = vec![];
        for (order, node) in query.series.iter().enumerate() {
            let sql = self.spread(query, node, &range).map_err(hogql)?;
            let answer = self.run(&sql, self.age(&range)).await?;
            made.push(Made::of(&answer));
            let found: HashMap<i64, &Vec<Value>> = answer
                .rows
                .rows
                .iter()
                .filter_map(|row| Some((range.key(row.first()?.as_str()?)?, row)))
                .collect();
            let name = node.custom_name.clone().filter(|name| !name.is_empty());
            let name = name.or_else(|| node.event_name(self.target));
            let label = format!(
                "{} - {}",
                name.unwrap_or_else(|| "All events".to_owned()),
                node.math_property.as_deref().unwrap_or_default()
            );
            for bucket in &buckets {
                let row = found.get(&bucket.key);
                let mut one = json!({
                    "day": range.day(bucket), "label": range.label(bucket),
                    "series_index": order, "series_label": label,
                });
                for (at, name) in BOX.iter().enumerate() {
                    one[name] = json_number(number(row.and_then(|row| row.get(at + 1))));
                }
                results.push(one);
            }
        }
        let mut response = Made::all(made).response(results.into());
        let more = &mut response.more;
        more.insert("resolved_date_range".into(), resolved(&range));
        Ok(response)
    }

    fn spread(&self, query: &TrendsQuery, node: &Node, range: &Range) -> Result<Query, Error> {
        let time = || field(["timestamp"]);
        let mut all = self.trends_conditions(query, &job(node, range))?;
        all.extend(range.conditions(&time()));
        let bucket = range.interval.start_of(time()).named("bucket");
        let numbers = |value: Expr| {
            let value = call("toFloat", [value]);
            let quantile = |level: f64| call_with("quantile", [level.into()], [value.clone()]);
            let plain = |name| call(name, [value.clone()]);
            let all = [
                plain("min"),
                quantile(0.25),
                quantile(0.5),
                quantile(0.75),
                plain("max"),
                plain("avg"),
                plain("count"),
            ];
            let named = all.into_iter().zip(BOX);
            named.map(|(value, name)| value.named(format!("{name}_value")))
        };
        Ok(match self.amount(node)? {
            Amount::Event(value) => {
                let columns = [bucket].into_iter().chain(numbers(value));
                select(columns).from("events").filter(and(all))
            }
            Amount::Session(property) => {
                let session = call("any", [field(["session", &property])]).named("number");
                let inner = select([bucket, session])
                    .from("events")
                    .filter(and(all))
                    .group_by([field(["$session_id"]), field(["bucket"])]);
                let bucket = field(["bucket"]).named("bucket");
                select([bucket].into_iter().chain(numbers(field(["number"]))))
                    .from_query(inner.build(), "sessions_of_events")
            }
        }
        .group_by([field(["bucket"])])
        .build())
    }

    /// Events or people by the day of the week and the hour, of the first series.
    /// `is_alone` for queries of the kind `CalendarHeatmapQuery`.
    pub async fn calendar(&self, node: &Value, is_alone: bool) -> Result<QueryResponse, ApiError> {
        let query = TrendsQuery::read(node)?;
        let own: HeatmapQuery = read(node)?;
        let series = &query.series[0];
        let mut counted = series.clone();
        if let Some(goal) = own.conversion_goal.filter(|_| series.kind != "ActionsNode") {
            // The goal takes the place of the event, and the filters stay.
            if let Some(event) = goal.custom_event_name {
                counted.kind = "EventsNode".into();
                counted.event = Some(event);
            } else if !goal.action_id.is_null() {
                counted.kind = "ActionsNode".into();
                counted.id = goal.action_id;
            }
        }
        let interval = query.interval.unwrap_or_default().min(Interval::Day);
        let input = query.date_range.clone().unwrap_or_default();
        let counts = std::slice::from_ref(&counted);
        let mut range = self.range(&input, interval, counts).await?;
        range.is_widened = false;
        let filter = own.calendar_heatmap_filter.unwrap_or_default();
        let by_session = filter.bucket_by_session_start == Some(true);
        let people = counted.math() == "dau";
        let sql = self.hours(&query, &counted, &range, people, by_session);
        let answer = self.run(&sql.map_err(hogql)?, self.age(&range)).await?;

        // By day and hour. With people, -1 is any: one person can come at several hours.
        let mut cells: BTreeMap<(i64, i64), f64> = BTreeMap::new();
        for row in &answer.rows.rows {
            let at = |at: usize| row.get(at).and_then(Value::as_i64).unwrap_or(0);
            let (day, hour, count) = (at(0), at(1), number(row.get(2)));
            let places = match people {
                true => vec![(day, hour)],
                false => vec![(day, hour), (day, -1), (-1, hour), (-1, -1)],
            };
            for place in places {
                *cells.entry(place).or_default() += count;
            }
        }
        let total = json_number(cells.get(&(-1, -1)).copied().unwrap_or(0.0));
        let (mut data, mut days, mut hours) = (vec![], vec![], vec![]);
        for ((day, hour), count) in cells {
            let value = json_number(count);
            match (day, hour) {
                (-1, -1) => {}
                (day, -1) => days.push(json!({"row": day, "value": value})),
                (-1, hour) => hours.push(json!({"column": hour, "value": value})),
                _ => data.push(json!({"row": day, "column": hour, "value": value})),
            }
        }
        let map = json!({"data": data, "rowAggregations": days, "columnAggregations": hours,
            "allAggregations": total});
        let results = match is_alone {
            true => map,
            false => json!([{
                "label": series.event_name(self.target).unwrap_or_else(|| "All events".to_owned()),
                "order": 0,
                "custom_name": series.given_name(self.target),
                "data": [],
                "aggregated_value": total,
                "count": total,
                "calendar_heatmap_data": map,
            }]),
        };
        let mut response = Made::of(&answer).response(results);
        let more = &mut response.more;
        more.insert("resolved_date_range".into(), resolved(&range));
        Ok(response)
    }

    /// Rows with the day, the hour and the number.
    fn hours(
        &self,
        query: &TrendsQuery,
        node: &Node,
        range: &Range,
        people: bool,
        by_session: bool,
    ) -> Result<Query, Error> {
        let time = || field(["timestamp"]);
        let day = |time| call("toDayOfWeek", [time]).named("day");
        let hour = |time| call("toHour", [time]).named("hour");
        let by = || [field(["day"]), field(["hour"])];
        let mut all = self.trends_conditions(query, &job(node, range))?;
        if !people {
            all.extend(range.conditions(&time()));
            let count = call("count", []).named("value");
            let events = select([day(time()), hour(time()), count]).from("events");
            return Ok(events.filter(and(all)).group_by(by()).build());
        }
        let actor = || field(["actor"]).named("actor");
        let seen = if by_session {
            let mut earlier = range.clone();
            earlier.from -= Duration::hours(LONGEST_SESSION);
            // The day of the week is that of the start.
            earlier.days_of_week = None;
            all.extend(earlier.conditions(&time()));
            all.push(compare(CompareOp::NotEq, field(["$session_id"]), ""));
            let first = call(
                "tuple",
                [time(), call("cityHash64", [field(["distinct_id"])])],
            );
            let starts = select([
                // Always the same one, if there are several.
                call("argMin", [self.actor(None), first]).named("actor"),
                call("min", [time()]).named("start"),
            ])
            .from("events")
            .filter(and(all))
            .group_by([field(["$session_id"])]);
            let start = || field(["start"]);
            select([actor(), day(start()), hour(start())])
                .from_query(starts.build(), "starts")
                .filter(and(range.conditions(&start())))
        } else {
            all.extend(range.conditions(&time()));
            select([self.actor(None).named("actor"), day(time()), hour(time())])
                .from("events")
                .filter(and(all))
        };
        // Each person once for each hour of the week, and then for each sum.
        let seen = seen.group_by([field(["actor"]), field(["day"]), field(["hour"])]);
        let place = expr_template(
            "arrayJoin([(toInt(day), toInt(hour)), (toInt(day), -1), (-1, toInt(hour)), (-1, -1)])",
            &[],
        )?;
        let places = select([actor(), place.named("place")]).from_query(seen.build(), "seen");
        let columns = [
            expr_template("place.1", &[])?.named("day"),
            expr_template("place.2", &[])?.named("hour"),
            call("uniqExact", [field(["actor"])]).named("value"),
        ];
        Ok(select(columns)
            .from_query(places.build(), "places")
            .group_by(by())
            .build())
    }
}

fn job<'q>(node: &'q Node, range: &Range) -> Job<'q> {
    Job {
        node,
        order: 0,
        range: range.clone(),
        is_previous: false,
        cohort: None,
    }
}
